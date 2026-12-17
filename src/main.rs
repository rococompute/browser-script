mod browser;
use browser::Browser;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use url::Url;
include!(concat!(env!("OUT_DIR"), "/queries.rs"));
type Result<T> = std::result::Result<T, String>;

#[derive(Debug)]
enum Word {
    Literal(String),
    Variable(String),
    Query(Vec<Word>),
}
struct Parser<'a>(std::iter::Peekable<std::str::Chars<'a>>);
impl Parser<'_> {
    fn words(&mut self, nested: bool) -> Result<Vec<Word>> {
        let mut words = Vec::new();
        while let Some(c) = self.0.next() {
            match c {
                c if c.is_whitespace() => continue,
                ']' if nested => return Ok(words),
                ']' => return Err(r#"unexpected ]; quote selectors containing brackets, e.g. [text "label[for=task]"]"#.into()),
                '[' => words.push(Word::Query(self.words(true)?)),
                '"' | '\'' => {
                    let mut text = String::new();
                    loop {
                        match self.0.next() {
                            Some(end) if end == c => break,
                            Some('\\') => text.push(self.0.next().ok_or("unfinished escape")?),
                            Some(c) => text.push(c),
                            None => return Err("unterminated quoted string".into()),
                        }
                    }
                    words.push(Word::Literal(text))
                }
                _ => {
                    let mut text = c.to_string();
                    while self
                        .0
                        .peek()
                        .is_some_and(|c| !c.is_whitespace() && *c != ']')
                    {
                        text.push(self.0.next().unwrap())
                    }
                    words.push(if let Some(var) = text.strip_prefix('$') {
                        Word::Variable(var.into())
                    } else {
                        Word::Literal(text)
                    })
                }
            }
        }
        if nested {
            Err("missing ]".into())
        } else {
            Ok(words)
        }
    }
}
enum Step {
    Command(Vec<Word>),
    Loop(String, Word, Vec<(usize, Step)>),
}
fn block(
    lines: &mut std::iter::Enumerate<std::str::Lines>,
    nested: bool,
) -> Result<Vec<(usize, Step)>> {
    let mut body = Vec::new();
    while let Some((idx, line)) = lines.next() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "}" {
            if nested {
                return Ok(body);
            }
            return Err(format!("line {}: unexpected }}", idx + 1));
        }
        let mut words = Parser(line.chars().peekable())
            .words(false)
            .map_err(|e| format!("line {}: {e}", idx + 1))?;
        let step = if matches!(words.first(),Some(Word::Literal(s)) if s=="foreach") {
            match words.as_slice() {
                [_, Word::Literal(name), _, Word::Literal(brace)] if brace == "{" => {
                    let name = name.clone();
                    Step::Loop(name, words.remove(2), block(lines, true)?)
                }
                _ => return Err(format!("line {}: expected foreach name list {{", idx + 1)),
            }
        } else {
            Step::Command(words)
        };
        body.push((idx + 1, step));
    }
    if nested {
        Err("missing closing }".into())
    } else {
        Ok(body)
    }
}

struct Script {
    browser: Browser,
    vars: HashMap<String, Value>,
}
impl Script {
    fn value(&mut self, w: &Word) -> Result<Value> {
        match w {
            Word::Literal(s) => Ok(json!(s)),
            Word::Variable(s) => self
                .vars
                .get(s)
                .cloned()
                .ok_or_else(|| format!("unknown variable {s}")),
            Word::Query(words) => self.query(words),
        }
    }
    fn string(&mut self, w: &Word) -> Result<String> {
        self.value(w)?
            .as_str()
            .map(str::to_owned)
            .ok_or("expected a string".into())
    }
    fn text(&mut self, selector: &str) -> Result<Value> {
        self.browser.eval(&format!("({TEXT})({})", json!(selector)))
    }
    fn query(&mut self, words: &[Word]) -> Result<Value> {
        match words {
            [Word::Literal(name)] if name == "location" => self.browser.eval(LOCATION),
            [Word::Literal(name), arg] if name == "text" => {
                let selector = self.string(arg)?;
                self.text(&selector)
            }
            [Word::Literal(name), arg] if name == "exists" || name == "checked" => {
                let selector = json!(self.string(arg)?);
                let expr = if name == "exists" {
                    format!("document.querySelector({selector}) !== null")
                } else {
                    format!("document.querySelector({selector}).checked")
                };
                self.browser.eval(&expr)
            }
            [Word::Literal(name), args @ ..] if name == "links" => {
                let mut same = false;
                let mut unique = false;
                let mut limit = usize::MAX;
                let mut opts = args.iter();
                while let Some(w) = opts.next() {
                    match self.string(w)?.as_str() {
                        "-same-origin" => same = true,
                        "-unique" => unique = true,
                        "-limit" => {
                            limit = self
                                .string(opts.next().ok_or("missing link limit")?)?
                                .parse()
                                .map_err(|_| "invalid link limit")?
                        }
                        opt => return Err(format!("unknown links option {opt}")),
                    }
                }
                let location = self.browser.eval(LOCATION)?;
                let base = Url::parse(location.as_str().ok_or("invalid page location")?)
                    .map_err(|e| e.to_string())?;
                let raw = self.browser.eval(LINKS)?;
                let mut seen = HashSet::new();
                let links: Vec<_> = raw
                    .as_array()
                    .ok_or("expected links")?
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| {
                        (!same || Url::parse(s).is_ok_and(|u| u.origin() == base.origin()))
                            && (!unique || seen.insert((*s).to_owned()))
                    })
                    .take(limit)
                    .collect();
                Ok(json!(links))
            }
            [Word::Literal(name), ..] if matches!(name.as_str(), "text" | "exists" | "checked") => {
                Err(format!(
                    "expected [{name} SELECTOR]; quote a selector containing spaces or brackets"
                ))
            }
            _ => Err("unknown query; see bs --help".into()),
        }
    }
    fn command(&mut self, words: &[Word]) -> Result<()> {
        match words {
            [Word::Literal(cmd), url] if cmd == "open" => {
                let address = self.string(url)?;
                self.browser.open(&address)?
            }
            [Word::Literal(cmd), file] if cmd == "preview" => {
                let file = self.string(file)?;
                let bytes = fs::read(&file).map_err(|e| format!("{file}: {e}"))?;
                self.browser.preview(&bytes)?;
            }
            [Word::Literal(cmd)] if cmd == "reload" => self.browser.reload()?,
            [Word::Literal(cmd), selector] if cmd == "click" || cmd == "focus" => {
                let selector = json!(self.string(selector)?);
                self.browser
                    .eval(&format!("document.querySelector({selector}).{cmd}()"))?;
            }
            [Word::Literal(cmd), selector, value] if cmd == "fill" => {
                let selector = json!(self.string(selector)?);
                let value = self.string(value)?;
                self.browser.eval(&format!(
                    "{{let el=document.querySelector({selector}); el.focus(); el.select()}}"
                ))?;
                self.browser
                    .call("Input.insertText", json!({"text":value}))?;
            }
            [Word::Literal(cmd), key] if cmd == "press" => {
                let key = self.string(key)?;
                self.browser.press(&key)?;
            }
            [Word::Literal(cmd), query, expected] if cmd == "expect" => {
                let value = self.value(query)?;
                let actual = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string());
                let expected = self.string(expected)?;
                if actual != expected {
                    return Err(format!("expected {expected:?}, got {actual:?}"));
                }
            }
            [Word::Literal(cmd), Word::Literal(var), w] if cmd == "set" => {
                let val = self.value(w)?;
                self.vars.insert(var.clone(), val);
            }
            [Word::Literal(cmd), args @ ..] if cmd == "print" => {
                let mut fields = Vec::new();
                for arg in args {
                    let val = self.value(arg)?;
                    fields.push(match val {
                        Value::String(s) => s,
                        v => v.to_string(),
                    })
                }
                println!("{}", fields.join("\t"))
            }
            [Word::Literal(cmd), Word::Literal(kind), arg, tail @ ..]
                if cmd == "wait" && kind == "text" =>
            {
                let selector = self.string(arg)?;
                let timeout = match tail {
                    [] => Duration::from_secs(15),
                    [Word::Literal(flag), v] if flag == "-timeout" => duration(&self.string(v)?)?,
                    _ => return Err("expected -timeout DURATION".into()),
                };
                let start = Instant::now();
                loop {
                    if self
                        .text(&selector)?
                        .as_str()
                        .is_some_and(|s| !s.is_empty())
                    {
                        break;
                    }
                    if start.elapsed() >= timeout {
                        return Err(format!("timed out waiting for text in {selector}"));
                    }
                    thread::sleep(Duration::from_millis(100))
                }
            }
            [Word::Literal(cmd), ..] if cmd == "expect" => {
                return Err(r#"expected expect QUERY VALUE; quote multiword values, e.g. expect [text h1] 'Soma TODO'"#.into())
            }
            _ => return Err(format!("invalid command or arguments: {:?}", words.first())),
        }
        Ok(())
    }
    fn execute(&mut self, body: &[(usize, Step)]) -> Result<()> {
        for (line, step) in body {
            match step {
                Step::Command(words) => self
                    .command(words)
                    .map_err(|e| format!("line {line}: {e}"))?,
                Step::Loop(name, source, steps) => {
                    let value = self
                        .value(source)
                        .map_err(|e| format!("line {line}: {e}"))?;
                    for item in value
                        .as_array()
                        .ok_or_else(|| format!("line {line}: foreach requires a list"))?
                    {
                        self.vars.insert(name.clone(), item.clone());
                        self.execute(steps)?
                    }
                }
            }
        }
        Ok(())
    }
}
fn duration(s: &str) -> Result<Duration> {
    if let Some(n) = s.strip_suffix("ms") {
        if let Ok(n) = n.parse() {
            return Ok(Duration::from_millis(n));
        }
    }
    if let Some(n) = s.strip_suffix('s') {
        if let Ok(n) = n.parse() {
            return Ok(Duration::from_secs(n));
        }
    }
    Err("duration must use integer seconds or milliseconds".into())
}
const USAGE: &str = "Usage: bs --endpoint \"<url>\" file.bs";
fn run() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if matches!(args.as_slice(),[s] if s=="--help" || s=="-h") {
        println!("{USAGE}\nIn a browser-enabled guest: bs --endpoint \"$(browser)\" test.bs\nCommands: open URL | preview HTML_FILE | wait text SELECTOR | click SELECTOR | focus SELECTOR | fill SELECTOR VALUE | press Enter|Tab|Space|Escape|Backspace | reload | expect QUERY VALUE | print QUERY\nUse single or double quotes around selectors with spaces or brackets and values with spaces.\nQueries: [location] [text SELECTOR] [exists SELECTOR] [checked SELECTOR] [links]");
        return Ok(());
    }
    let [flag, endpoint, file] = args.as_slice() else {
        return Err(USAGE.into());
    };
    if flag != "--endpoint" || Path::new(file).extension().and_then(|v| v.to_str()) != Some("bs") {
        return Err(USAGE.into());
    }
    let source = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let body = block(&mut source.lines().enumerate(), false)?;
    Script {
        browser: Browser::connect(endpoint)?,
        vars: HashMap::new(),
    }
    .execute(&body)
}
fn main() {
    if let Err(e) = run() {
        eprintln!("bs: {e}");
        std::process::exit(1)
    }
}
