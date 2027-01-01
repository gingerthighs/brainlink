#![windows_subsystem = "windows"]
//! The BrainLink window. It only runs while it is open: everything that has to
//! go on in the background happens in the `brainlink` service.
//!
//! The window shows the same pages as the web page of the server. They come
//! from this program, through an address that exists only in this window.

mod bridge;
mod link;
#[cfg(debug_assertions)]
mod serve;
mod system;
#[cfg(test)]
mod ui_test;
mod window;

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    match arg.as_str() {
        // At login, Windows starts this program instead of the service itself,
        // because a console program would open a window.
        "background" => link::start_service(),
        // While developing: the same page with the same bridge in any browser.
        #[cfg(debug_assertions)]
        "serve" => {
            let server = serve::Server::start(4892, Vec::new());
            println!("{}", server.address);
            loop {
                std::thread::park();
            }
        }
        place => {
            // After an update, the installer starts the new window like this.
            system::prepare(place == "updated");
            window::run(if place.starts_with("#/") { place } else { "" });
        }
    }
}
