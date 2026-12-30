#![cfg_attr(not(test), windows_subsystem = "windows")]

mod schedule;
mod shutdown;
mod surface;
mod ui;
mod win;

fn main() {
    win::run();
}
