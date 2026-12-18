use forge_tools::lsp::{LspClient, Position};
use std::{
    env,
    io::{self, Read},
    process::Command,
    time::Duration,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = env::args().skip(1);
    let uri = arguments.next().ok_or("expected document URI")?;
    let language = arguments.next().ok_or("expected language ID")?;
    let completion_at = arguments
        .next()
        .ok_or("expected completion byte offset")?
        .parse()?;
    let definition_at = arguments
        .next()
        .ok_or("expected definition byte offset")?
        .parse()?;
    let mut command = Command::new(arguments.next().ok_or("expected server executable")?);
    command.args(arguments);
    let mut text = String::new();
    io::stdin().read_to_string(&mut text)?;
    let completion = Position::at(&text, completion_at)?;
    let definition = Position::at(&text, definition_at)?;
    let mut client = LspClient::start(&mut command, None, Duration::from_secs(10), |kind, _| {
        eprintln!("notification {kind}")
    })?;
    client.did_open(&uri, &language, "")?;
    client.did_change(&uri, &text)?;
    let result = client.completion(&uri, completion)?;
    let items = result.as_array().or_else(|| result["items"].as_array());
    println!("Completion count {}", items.map_or(0, Vec::len));
    if let Some(items) = items {
        for item in items.iter().take(5) {
            println!("  {}", item["label"]);
        }
    }
    println!("Definition {}", client.definition(&uri, definition)?);
    client.did_close(&uri)?;
    client.shutdown()?;
    Ok(())
}
