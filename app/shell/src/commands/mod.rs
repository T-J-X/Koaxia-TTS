//! The commands the page calls (`js/api.js`: `call(cmd, args)`). One file per area; each declares its
//! commands once with [`area_commands!`], and [`handler`] routes a call to its area by name. A new
//! command is added in its area's file only: this file lists the areas, not the commands.

use tauri::Runtime;
use tauri::ipc::Invoke;

pub mod app;
pub mod health;
pub mod models;
/// The installer's window: a process of its own, so not one of the app's [`areas`].
#[cfg(windows)]
pub mod setup;
pub mod update;
pub mod voice;
pub mod wow;

/// Declares an area's commands: `COMMANDS` (their names) and `handler()` (Tauri's handler for them).
macro_rules! area_commands {
    ($($cmd:ident),* $(,)?) => {
        /// The commands of this area, by name.
        pub const COMMANDS: &[&str] = &[$(stringify!($cmd)),*];

        /// Tauri's invoke handler for this area's commands.
        pub fn handler<R: tauri::Runtime>() -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
            tauri::generate_handler![$($cmd),*]
        }
    };
}
pub(crate) use area_commands;

type AreaHandler<R> = Box<dyn Fn(Invoke<R>) -> bool + Send + Sync>;

/// Every area: its command names and its handler.
fn areas<R: Runtime>() -> Vec<(&'static [&'static str], AreaHandler<R>)> {
    vec![
        (app::COMMANDS, Box::new(app::handler::<R>())),
        (health::COMMANDS, Box::new(health::handler::<R>())),
        (voice::COMMANDS, Box::new(voice::handler::<R>())),
        (wow::COMMANDS, Box::new(wow::handler::<R>())),
        (models::COMMANDS, Box::new(models::handler::<R>())),
        (update::COMMANDS, Box::new(update::handler::<R>())),
    ]
}

/// The app's invoke handler: a call goes to the area that declares it (unknown names: "not found").
pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    let areas = areas::<R>();
    move |invoke: Invoke<R>| {
        let found = areas
            .iter()
            .position(|(names, _)| names.contains(&invoke.message.command()));
        match found {
            Some(i) => (areas[i].1)(invoke),
            None => false,
        }
    }
}

/// Every command name, in area order.
#[cfg(test)]
pub fn all_commands() -> Vec<&'static str> {
    areas::<tauri::Wry>()
        .iter()
        .flat_map(|(names, _)| names.iter().copied())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_name_is_unique() {
        let all = all_commands();
        let mut seen = std::collections::BTreeSet::new();
        for name in &all {
            assert!(seen.insert(*name), "{name} is declared in two areas");
        }
        for name in ["app_info", "ui_ready", "server_call", "health"] {
            assert!(all.contains(&name), "{name} is missing");
        }
    }
}
