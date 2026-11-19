use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Config(PathBuf);
impl Config {
    fn new(text: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "tern-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("config.toml"), text).unwrap();
        Self(path)
    }
    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tern"));
        command.arg("--config").arg(self.0.join("config.toml"));
        command
    }
}
impl Drop for Config {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn validate_and_explain_do_not_launch_browsers() {
    let config = Config::new(tern::config::EXAMPLE);
    let output = config.command().arg("validate").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = config
        .command()
        .args(["explain", "https://github.com/zed-industries/zed"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Target: work (com.google.Chrome)"));
    let output = config
        .command()
        .args([
            "explain",
            "https://docs.example.org/",
            "--source",
            "com.tinyspeck.slackmacgap",
        ])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&output.stdout).contains("Target: work"));
    let output = config
        .command()
        .args(["explain", "https://docs.example.org/"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&output.stdout).contains("Target: safari"));
}

#[test]
fn invalid_config_or_url_exits_unsuccessfully() {
    let config = Config::new("fallback = 'missing'");
    assert!(
        !config
            .command()
            .arg("validate")
            .output()
            .unwrap()
            .status
            .success()
    );
    let config = Config::new(tern::config::EXAMPLE);
    assert!(
        !config
            .command()
            .args(["explain", "file:///tmp/example"])
            .output()
            .unwrap()
            .status
            .success()
    );
}
