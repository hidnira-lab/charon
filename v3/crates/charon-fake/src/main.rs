//! `charon-fake [--scenario <file>] [--speed <n>] [--auto] [--pipe <name>]`
//! See the library. Without a scenario it has no servers and only answers.

#[cfg(not(windows))]
fn main() {
    eprintln!("charon-fake runs on Windows only for now");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() -> Result<(), String> {
    use charon_core::scenario;
    use charon_service::pipe::win;

    let (mut pipe, mut file, mut speed, mut auto) =
        (charon_fake::PIPE_NAME.to_owned(), None, 1.0, false);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--scenario" => file = Some(value()?),
            "--speed" => speed = value()?.parse().map_err(|e| format!("--speed: {e}"))?,
            "--pipe" => pipe = value()?,
            "--auto" => auto = true,
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    let text = match &file {
        Some(f) => std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?,
        None => r#"{"name":"empty","description":"","config":{},"steps":[]}"#.into(),
    };
    let sc = scenario::parse(&text)?;
    println!(
        "scenario {:?}: {} steps, pipe {pipe}",
        sc.name,
        sc.steps.len()
    );
    let server = charon_fake::server(sc, speed, auto);
    let sid = win::current_user_sid().map_err(|e| e.to_string())?;
    let listener = win::Listener::bind(&pipe, &sid).map_err(|e| format!("{pipe}: {e}"))?;
    win::serve(listener, &server, &sid, |why| eprintln!("refused: {why}"))
        .map_err(|e| e.to_string())
}
