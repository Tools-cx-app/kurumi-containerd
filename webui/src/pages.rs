// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

mod config;
mod containers;
mod dashboard;
mod details;
mod login;
mod logs;
mod migration;
mod services;
mod system;
mod tasks;

use tessera_components::column::column;
use tessera_foundation::modifier::ModifierExt as _;
use tessera_ui::{Modifier, tessera};

use crate::{api::App, state::Page};
pub use login::login;

#[tessera]
pub fn content(app: App, page: Page, mobile: bool) {
    column()
        .modifier(Modifier::new().weight(1.0).fill_max_width())
        .children(move || match &page {
            Page::Overview => {
                containers::list(app, mobile, true);
            }
            Page::Containers => {
                containers::list(app, mobile, false);
            }
            Page::Detail(name) => {
                details::details(app, name.clone(), mobile);
            }
            Page::Config(_) => {
                config::editor(app);
            }
            Page::Services(name, manager) => {
                services::services(app, name.clone(), *manager);
            }
            Page::Logs(source) => {
                logs::logs(app, source.clone());
            }
            Page::Migration => {
                migration::migration(app);
            }
            Page::Tasks => {
                tasks::list(app);
            }
            Page::Task(_) => {
                tasks::details(app);
            }
            Page::System => {
                system::system(app);
            }
        });
}
