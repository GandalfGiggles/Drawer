// No black console window behind the finished app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod clipboard;
mod colors;
mod crew;
mod cropping;
mod demo;
mod display;
mod docks;
mod edit;
mod files;
mod headless;
mod home;
mod icons;
mod keys;
mod layers;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod mac_letters;
#[cfg(target_os = "macos")]
mod mac_menus;
mod maker;
mod menus;
mod motion;
mod options;
mod painter;
mod panel_thread;
mod panels;
mod placing;
mod platform;
mod recovery;
mod remember;
mod robot;
mod shared;
mod shelf;
mod shortcuts;
mod speed_test;
mod stamp;
mod studio;
mod window;

use std::process::ExitCode;

use options::Options;

fn main() -> ExitCode {
    let options = match Options::parse(std::env::args_os().skip(1)) {
        Ok(options) => options,
        Err(problem) => return failed(&problem),
    };
    let quiet = options.speed_test.is_some() || options.no_window.is_some();
    let result = if options.no_window.is_some() || options.demo.is_some() {
        headless::run(&options)
    } else {
        window::run(options)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            if !quiet {
                rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Error)
                    .set_title("Drawer")
                    .set_description(format!("Drawer has to stop. {problem}"))
                    .show();
            }
            failed(&problem.to_string())
        }
    }
}

fn failed(problem: &str) -> ExitCode {
    eprintln!("Drawer: {problem}");
    ExitCode::FAILURE
}
