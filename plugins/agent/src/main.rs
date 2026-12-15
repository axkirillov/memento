mod agent;
mod commit;
mod context;
mod mcp;
mod serve;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["serve"] => serve::run(),
        ["mcp", socket, path] => mcp::run(socket, path),
        _ => {
            eprintln!("usage: memento-agent serve | memento-agent mcp <nvim socket> <file>");
            std::process::exit(2);
        }
    }
}
