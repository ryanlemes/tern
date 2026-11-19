use std::{fmt::Write, hint::black_box, time::Instant};

use tern::{config, routing::Request};

fn main() {
    let mut config = String::from(
        r#"
fallback = "safari"

[targets.safari]
bundle_id = "com.apple.Safari"

[targets.work]
bundle_id = "com.google.Chrome"
profile = "Profile 1"
"#,
    );
    for i in 0..50 {
        writeln!(
            config,
            r#"
[[rules]]
name = "Rule {i}"
host = "host{i}.example.com"
include_subdomains = true
url_pattern = "https://*/projects/*"
target = "work"
"#,
        )
        .unwrap();
    }

    let router = config::parse(&config).unwrap();
    let request = Request::parse(
        "https://host49.example.com/projects/tern?tab=overview",
        None,
    )
    .unwrap();
    assert_eq!(router.route(&request).rule_name, Some("Rule 49"));
    let iterations = 100_000;
    let start = Instant::now();
    for _ in 0..iterations {
        black_box(black_box(&router).route(black_box(&request)));
    }
    let elapsed = start.elapsed();
    println!("Routing only (50 rules, final rule matches, {iterations} iterations)");
    println!(
        "Mean {:.0} ns/decision",
        elapsed.as_nanos() as f64 / iterations as f64
    );
}
