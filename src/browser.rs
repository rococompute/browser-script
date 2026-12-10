use serde_json::{json, Value};
use std::{
    net::{TcpStream, ToSocketAddrs},
    thread,
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};
use url::Url;
type Result<T> = std::result::Result<T, String>;
const LIMIT: Duration = Duration::from_secs(20);

pub struct Browser {
    ws: WebSocket<TcpStream>,
    id: u64,
    session: Option<String>,
}

impl Browser {
    pub fn connect(endpoint: &str) -> Result<Self> {
        let url = Url::parse(endpoint).map_err(|e| e.to_string())?;
        if url.scheme() != "ws" {
            return Err("expected a ws:// CDP endpoint".into());
        }
        let host = url
            .host_str()
            .ok_or("missing CDP host")?
            .trim_matches(['[', ']']);
        let port = url.port_or_known_default().ok_or("missing CDP port")?;
        let addresses = (host, port).to_socket_addrs().map_err(|e| e.to_string())?;
        let tcp = addresses
            .filter_map(|a| TcpStream::connect_timeout(&a, LIMIT).ok())
            .next()
            .ok_or("could not connect to CDP")?;
        tcp.set_read_timeout(Some(LIMIT))
            .and_then(|_| tcp.set_write_timeout(Some(LIMIT)))
            .map_err(|e| e.to_string())?;
        let (ws, _) = tungstenite::client(endpoint, tcp).map_err(|e| e.to_string())?;
        let mut browser = Self {
            ws,
            id: 0,
            session: None,
        };
        if !url.path().starts_with("/devtools/page/") {
            let targets = browser.call("Target.getTargets", json!({}))?;
            let target = targets["targetInfos"]
                .as_array()
                .and_then(|v| v.iter().find(|t| t["type"] == "page"))
                .map(|t| t["targetId"].clone());
            let target = match target {
                Some(t) => t,
                None => browser.call("Target.createTarget", json!({"url":"about:blank"}))?
                    ["targetId"]
                    .clone(),
            };
            let attached = browser.call(
                "Target.attachToTarget",
                json!({"targetId":target,"flatten":true}),
            )?;
            browser.session = Some(
                attached["sessionId"]
                    .as_str()
                    .ok_or("missing CDP session")?
                    .into(),
            );
        }
        Ok(browser)
    }
    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        let mut msg = json!({"id":self.id,"method":method,"params":params});
        if let Some(id) = &self.session {
            msg["sessionId"] = json!(id)
        }
        self.ws
            .send(Message::text(msg.to_string()))
            .map_err(|e| e.to_string())?;
        let deadline = Instant::now() + LIMIT;
        loop {
            let left = deadline
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
                .ok_or_else(|| format!("{method} timed out"))?;
            self.ws
                .get_mut()
                .set_read_timeout(Some(left))
                .map_err(|e| e.to_string())?;
            match self.ws.read().map_err(|e| format!("{method}: {e}"))? {
                Message::Text(data) => {
                    let reply: Value = serde_json::from_str(&data).map_err(|e| e.to_string())?;
                    if reply["id"] != self.id {
                        continue;
                    }
                    if let Some(err) = reply.get("error") {
                        return Err(format!("{method}: {err}"));
                    }
                    return Ok(reply["result"].clone());
                }
                Message::Close(_) => return Err("Chromium closed the CDP connection".into()),
                _ => {}
            }
        }
    }
    pub fn open(&mut self, address: &str) -> Result<()> {
        let nav = self.call("Page.navigate", json!({"url":address}))?;
        if let Some(err) = nav["errorText"].as_str() {
            return Err(format!("navigation to {address} failed: {err}"));
        }
        if nav["isDownload"] == true {
            return Err("navigation started a download".into());
        }
        if let Some(loader) = nav["loaderId"].as_str() {
            let deadline = Instant::now() + LIMIT;
            loop {
                let tree = self.call("Page.getFrameTree", json!({}))?;
                if tree["frameTree"]["frame"]["loaderId"] == loader {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(format!("document did not commit: {address}"));
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
        Ok(())
    }
    pub fn eval(&mut self, expression: &str) -> Result<Value> {
        let reply = self.call(
            "Runtime.evaluate",
            json!({"expression":expression,"returnByValue":true}),
        )?;
        if let Some(err) = reply.get("exceptionDetails") {
            return Err(format!("page query: {}", err["exception"]["description"]));
        }
        Ok(reply["result"]["value"].clone())
    }
}
