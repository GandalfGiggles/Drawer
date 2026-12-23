// No black console window behind the finished app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod options;
mod panels;
mod speed_test;
mod window;

use std::process::ExitCode;

use winit::event_loop::EventLoop;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("Drawer: {problem}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let options = options::Options::parse(std::env::args_os().skip(1))?;
    let mut drawer = window::Drawer::new(options);
    EventLoop::new()?.run_app(&mut drawer)?;
    drawer.result()
}
