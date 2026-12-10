use std::{env, fs, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=language/queries.soma");
    println!("cargo:rerun-if-env-changed=SOMA");
    let result = Command::new(env::var_os("SOMA").unwrap_or_else(|| "soma".into()))
        .args(["run", "language/queries.soma"])
        .output()
        .expect("run Soma compiler");
    let output = String::from_utf8(result.stdout).unwrap();
    let value = output
        .lines()
        .find_map(|line| line.trim().strip_prefix("= \""))
        .and_then(|line| line.strip_suffix('"'))
        .unwrap_or_else(|| {
            panic!(
                "Soma query compilation failed: {output} {}",
                String::from_utf8_lossy(&result.stderr)
            )
        });
    let mut code = String::new();
    let expressions: Vec<_> = value.split("@@@").collect();
    assert!(result.status.success() && expressions.len() == 3);
    for (name, expr) in ["LOCATION", "TEXT", "LINKS"].iter().zip(expressions) {
        code.push_str(&format!("pub const {name}: &str = {expr:?};\n"));
    }
    fs::write(
        Path::new(&env::var_os("OUT_DIR").unwrap()).join("queries.rs"),
        code,
    )
    .unwrap();
}
