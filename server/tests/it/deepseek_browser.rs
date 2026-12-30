//! The stand-in for DeepSeek's servers, for `tests/e2e/deepseek-chat.spec.ts`.
//!
//! It serves at the address the app was started with, `ATELIER_DEEPSEEK_SERVER`,
//! and has the official program to download. A line of its input changes what it
//! answers, and it ends with its input.
use crate::deepseek_app::program;
use crate::deepseek_service::{Download, Service};

#[tokio::test]
#[ignore = "started by tests/e2e/deepseek-chat.spec.ts"]
async fn serve() {
    let address = std::env::var("ATELIER_DEEPSEEK_SERVER").expect("ATELIER_DEEPSEEK_SERVER names the address to serve at");
    let service = Service::start_at(address.trim_start_matches("http://"));
    let program = program().await.expect("Atelier names the program it runs");
    service.offer(Download { row: program.row.clone(), file: program.package.clone(), cut_after: None });
    println!("\nserving");
    for line in std::io::stdin().lines().map_while(Result::ok) {
        match line.split(' ').collect::<Vec<_>>().as_slice() {
            ["balance", key, left] => service.set_balance(key, left),
            ["fail", times, status] => service.fail(times.parse().unwrap(), status.parse().unwrap()),
            ["download", "half"] => service.stop_halfway(true),
            ["download", "all"] => service.stop_halfway(false),
            unknown => panic!("{unknown:?} is nothing this stand-in does"),
        }
        println!("\ndone");
    }
}
