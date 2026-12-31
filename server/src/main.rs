//! Atelier — the server.
//!
//! An Axum-based HTTP server that serves the screens and answers the API
//! behind them. The one name the product answers to lives in `identity.rs`,
//! and bringing the server up in `app.rs`.

mod screens;

use atelier::{app, command_line, identity, needs, reachable, rules, service};

use std::env;
use std::net::SocketAddr;
use std::time::Duration;

fn main() {
    app::run(run());
}

async fn run() {
    // Every command is in one list (commands.rs). Help, the list itself and
    // anything not in it are answered there, before a command runs.
    let args: Vec<String> = env::args().skip(1).collect();
    let args = match atelier::commands::check_command(&args) {
        atelier::commands::CommandCheck::Pass(args) => args,
        atelier::commands::CommandCheck::Done(code) => std::process::exit(code),
    };
    if let Some(code) = atelier::commands::dispatch(&args).await { std::process::exit(code) }
    let asked = command_line::asked(args);
    // Root access answers before anything else is read or carried across: the
    // root helper runs as root, and must not make or move the user's files.
    if let command_line::Ask::Sudo(rest) = &asked {
        match atelier::root_grant::cli(rest) {
            Ok(code) => std::process::exit(code),
            Err(e) => {
                eprintln!("atelier sudo: {e}");
                std::process::exit(1);
            }
        }
    }
    let guidance_discovery = matches!(&asked, command_line::Ask::Tool { name, rest }
        if name == "skills" && matches!(rest.first().map(String::as_str),
            None | Some("locations" | "help" | "--help" | "-h"))
        || name == "memory" && matches!(rest.first().map(String::as_str),
            None | Some("locations" | "list" | "show" | "help" | "--help" | "-h")));
    // An install made under the earlier name is carried across before anything
    // reads the settings, so a person who upgrades finds their projects where
    // they left them rather than an empty list (bw-8um.3.8).
    // Source discovery must not copy an old installation or create settings.
    if !guidance_discovery {
        if let Err(e) = identity::adopt_earlier_install() {
            eprintln!("Could not migrate the previous installation: {e}");
        }
    }

    match asked {
        command_line::Ask::Run { open_browser } => app::serve(screens::get, open_browser).await,
        command_line::Ask::Help => print!("{}", command_line::help()),
        // Having the computer start it is one command, and taking that back
        // off is one command, so nobody edits a service file manually
        // (bw-8um.3.13).
        command_line::Ask::Service(action) => {
            if let Err(e) = service::run(action) {
                eprintln!("{e}");
                std::process::exit(1);
            }
            if action == service::Action::Install {
                if let Err(e) = rules::install_personal() {
                    eprintln!("warning: legacy cleanup failed: {e}");
                }
            }
        }
        // The third of the three commands a teammate types. Installing gets
        // them the program, `service install` has the computer keep it up, and
        // this one turns a folder they already have into a project it runs
        // (bw-8um.3.6).
        command_line::Ask::Init(rest) => match rules::init(&rest) {
            Ok(code) => std::process::exit(code),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        // Run by a provider, not typed by the user. A project's settings name
        // the hook as `atelier hook <name>` rather than a path on one machine.
        command_line::Ask::Hook { name, rest } => match rules::hook(&name, &rest) {
            Ok(code) => std::process::exit(code),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        // A joined project's instructions use this stable word instead of an
        // absolute path into one computer's application-data directory.
        command_line::Ask::Tool { name, rest } => match rules::tool(&name, &rest).await {
            Ok(code) => std::process::exit(code),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        command_line::Ask::Version => println!("{}", command_line::version()),
        // Every outside program the app starts, and whether this computer has
        // it. Nothing is started to answer it.
        command_line::Ask::Tools => print!("{}", needs::printed()),
        // The one step of reaching-from-away that needs a password, and so
        // the one step a settings screen cannot do for itself (bw-hdor.2).
        command_line::Ask::Remote(ask) => {
            if let Err(e) = atelier::remote::run(ask) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        // A copy the computer started at login printed its addresses into a
        // log nobody reads. Asking it where it is has to be something a person
        // can type, and it must not bring a second server up to answer
        // (bw-sxdg.1).
        command_line::Ask::Sudo(_) => unreachable!("answered above"),
        command_line::Ask::Where => print!("{}", whereabouts()),
        // Where this computer keeps this program's data, printed and nothing
        // else. Other programs can ask for it instead of duplicating
        // the platform-specific path rules.
        command_line::Ask::DataDir => match identity::data_dir() {
            Some(dir) => println!("{}", dir.display()),
            None => {
                eprintln!("Could not find the application data folder.");
                std::process::exit(1);
            }
        },
        // It used to start the server for anything it did not recognise, so a
        // mistyped flag looked like it had been taken and quietly wasn't.
        command_line::Ask::Unknown(word) => {
            eprintln!("{}: unknown command `{word}`.\n", identity::NAME);
            eprint!("{}", command_line::help());
            std::process::exit(2);
        }
    }
}

/// Where it can be opened, and whether anything is there.
///
/// The same lines the running copy prints, worked out the same way from the
/// same settings — because the copy that printed them may have been started by
/// the computer itself, hours ago, into a log the user never sees. Nothing
/// is started to answer this.
fn whereabouts() -> String {
    let port = reachable::port();
    let network = reachable::on_this_network();
    let name = reachable::name_on_this_network(network);
    let public = reachable::published_url();
    let mut said = format!("{} addresses\n", identity::DISPLAY);
    for line in reachable::openable_at(&reachable::bind_host(), port, network, name.as_deref(), public.as_deref()) {
        said.push_str(&format!("  {line}\n"));
    }
    said.push_str(if answering(port) {
        "Status: running\n"
    } else {
        "Status: stopped (run `atelier run`)\n"
    });
    said
}

/// Whether something already holds the port this would use.
fn answering(port: u16) -> bool {
    let here = SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&here, Duration::from_millis(400)).is_ok()
}
