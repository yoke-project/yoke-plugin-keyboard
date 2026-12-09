//! keyboard: the keyboard's layouts as Hyprland holds them, as a Yoke Plugin unit.
//!
//!   keyboard [--instance <signature>] [--rules <evdev.lst>]

use std::sync::Arc;
use std::time::Duration;

use keyboard::hypr::{event, locate, runtime_dir, Hyprland, Socket};
use keyboard::plugin::{declaration, handle, Keyboard};
use keyboard::xkb::RULES;
use tokio::sync::mpsc;
use yoke_sdk::plugin::{start, Event};

const SETTLE: Duration = Duration::from_millis(50);
const RETRY: Duration = Duration::from_secs(2);

async fn follow(k: Arc<Keyboard>, signature: Option<String>, said: mpsc::UnboundedSender<()>) {
    loop {
        let Ok(dir) = locate(&runtime_dir(), signature.as_deref()) else {
            tokio::time::sleep(RETRY).await;
            continue;
        };
        let socket = Socket { dir };
        let Ok(mut lines) = socket.events().await else {
            tokio::time::sleep(RETRY).await;
            continue;
        };
        k.attach(Some(Arc::new(socket) as Arc<dyn Hyprland>));
        let _ = said.send(());
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some((name, _)) = event(&line) {
                if name == "activelayout" || name == "configreloaded" {
                    let _ = said.send(());
                }
            }
        }
        k.attach(None);
        let _ = said.send(());
        tokio::time::sleep(RETRY).await;
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--manifest") {
        print!("{}", declaration().manifest());
        return;
    }
    let (mut signature, mut rules) = (None, RULES.to_string());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--instance" => signature = it.next().cloned(),
            "--rules" => rules = it.next().cloned().unwrap_or(rules),
            other => eprintln!("keyboard: {other} is not an argument it takes"),
        }
    }
    let unit = match start(&declaration()).await {
        Ok(unit) => Arc::new(unit),
        Err(err) => {
            eprintln!("keyboard: {err}");
            std::process::exit(1);
        }
    };
    let k = Keyboard::new(&rules);
    let (tx, mut said) = mpsc::unbounded_channel();
    tokio::spawn(follow(k.clone(), signature, tx));
    let _ = unit.health(0, "following the keyboard's layouts in Hyprland").await;
    let _ = k.refresh(unit.as_ref()).await;
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("keyboard listens for SIGTERM");
    loop {
        tokio::select! {
            event = unit.next() => match event {
                None | Some(Event::Ended(_)) => return,
                Some(Event::Activated(a)) => {
                    if let Err(err) = k.activated(unit.as_ref(), &a.stream).await {
                        eprintln!("keyboard: {err}");
                    }
                }
                Some(Event::Stopped { stream }) => k.stopped(&stream),
                Some(event) => {
                    let (unit, k) = (unit.clone(), k.clone());
                    tokio::spawn(async move {
                        if let Err(err) = handle(unit.as_ref(), &event, &k).await {
                            eprintln!("keyboard: {err}");
                        }
                    });
                }
            },
            Some(()) = said.recv() => {
                tokio::time::sleep(SETTLE).await;
                while said.try_recv().is_ok() {}
                let _ = k.refresh(unit.as_ref()).await;
            }
            _ = term.recv() => {
                let _ = unit.close().await;
                while let Some(event) = unit.next().await {
                    if matches!(event, Event::Ended(_)) {
                        break;
                    }
                }
                return;
            }
        }
    }
}
