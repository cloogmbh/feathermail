/// Like `println!`, but a closed stdout (piped into `head`, detached) never
/// takes the server down.
#[macro_export]
macro_rules! say {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}

pub mod api;
pub mod base64;
pub mod cli;
pub mod client;
pub mod compose;
pub mod extract;
pub mod id;
pub mod mail;
pub mod mcp;
pub mod providers;
pub mod relay;
pub mod search;
pub mod server;
pub mod smtp;
pub mod store;
pub mod tls;
