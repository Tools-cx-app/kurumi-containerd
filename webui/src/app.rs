// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use tessera_components::{
    alignment::CrossAxisAlignment,
    column::column,
    md3::{
        button::button,
        icon::icon,
        icon_button::icon_button,
        material_icons::filled,
        menus::{MenuController, MenuPlacement, menu_anchor, menu_item},
        navigation_bar::{navigation_bar, navigation_bar_item},
        text::text,
        theme::{MaterialTheme, material_theme},
    },
    modifier::ModifierExt as _,
    row::row,
    spacer::spacer,
};
use tessera_foundation::modifier::ModifierExt as _;
use tessera_i18n::{I18n, langid};
use tessera_ui::{
    Asset, Color, Dp, Model, Modifier, key, launch_once, remember, remember_with_key, tessera,
    use_context,
};
use wasm_bindgen::prelude::*;

use crate::{
    api::{self, App, Session, open},
    components::{gap, indicator, style, tr},
    pages,
    state::{LogSource, Page},
};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = kurumidroid, js_name = displayChanged)]
    async fn display_changed();
    #[wasm_bindgen(js_namespace = kurumidroid)]
    fn language(zh: bool);
}

fn display() -> (bool, bool) {
    let window = web_sys::window().unwrap();
    let matches = |query| {
        window
            .match_media(query)
            .ok()
            .flatten()
            .is_some_and(|media| media.matches())
    };
    (
        matches("(max-width: 840px)"),
        matches("(prefers-color-scheme: dark)"),
    )
}

#[tessera]
pub fn root() {
    let settings = remember(display);
    launch_once(async move {
        loop {
            display_changed().await;
            settings.set(display());
        }
    });
    let (mobile, dark) = settings.get();
    let theme = remember_with_key(dark, || {
        MaterialTheme::from_seed(Color::from_rgb_u8(0, 117, 95), dark)
    });
    material_theme()
        .theme(move || theme.get())
        .child(move || shell(mobile));
}

#[tessera]
fn shell(mobile: bool, app: Model<Session>) {
    let Some(page) = app.with(|s| s.page).get() else {
        pages::login(app, mobile);
        return;
    };
    let colors = use_context::<MaterialTheme>().unwrap().get().color_scheme;
    column()
        .modifier(
            Modifier::new()
                .fill_max_size()
                .background(colors.surface_container_low),
        )
        .children(move || {
            let current = page.clone();
            header(app, mobile);
            row()
                .modifier(Modifier::new().fill_max_width().weight(1.0))
                .children(move || {
                    if !mobile {
                        sidebar(app, current.clone());
                    }
                    let page = current.clone();
                    column()
                        .modifier(
                            Modifier::new()
                                .weight(1.0)
                                .fill_max_height()
                                .padding_symmetric(Dp(if mobile { 14.0 } else { 28.0 }), Dp(10.0)),
                        )
                        .children(move || {
                            title(app, page.clone());
                            key(&page, || pages::content(app, page.clone(), mobile));
                        });
                });
            if mobile {
                bottom(app, page.clone());
            }
        });
}

#[tessera]
fn header(app: App, mobile: bool) {
    let store = app.with(|s| s.store);
    let (available, reconnecting) = store.with(|s| (s.available, s.reconnecting > 0));
    let colors = use_context::<MaterialTheme>().unwrap().get().color_scheme;
    row()
        .modifier(
            Modifier::new()
                .fill_max_width()
                .height(Dp(64.0))
                .background(colors.surface_container_lowest)
                .padding_symmetric(Dp(if mobile { 10.0 } else { 22.0 }), Dp(0.0)),
        )
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .children(move || {
            icon()
                .painter(filled::VIEW_IN_AR_SVG)
                .size(Dp(30.0))
                .tint(colors.primary);
            gap(10.0);
            text(if mobile {
                "Kurumidroid"
            } else {
                "Kurumidroid"
            })
            .style(style(19.0, 650))
            .modifier(Modifier::new().weight(1.0))
            .single_line(true);
            let status = if reconnecting {
                "reconnecting"
            } else if !available {
                "offline"
            } else {
                "connected"
            };
            indicator(tr(status), available && !reconnecting);
            gap(6.0);
            more_menu(app);
        });
}

fn switch_language() {
    let i18n = I18n::current();
    let zh = i18n.locale() != langid!("zh");
    i18n.set_locale(if zh { langid!("zh") } else { langid!("en") });
    language(zh);
}

#[tessera]
pub fn language_button() {
    icon_button()
        .icon(filled::LANGUAGE_SVG)
        .accessibility_label(tr("language"))
        .on_click(switch_language);
}

#[tessera]
fn more_menu(app: App) {
    let controller = remember(MenuController::new);
    let page = app.with(|s| s.page);
    menu_anchor()
        .controller(controller)
        .placement(MenuPlacement::BelowEnd)
        .anchor_content(move || {
            let active = page.with(|page| matches!(page, Some(Page::Migration | Page::System)));
            icon_button()
                .icon(filled::MORE_VERT_SVG)
                .accessibility_label(tr("more"))
                .selected(active || controller.with(MenuController::is_open))
                .on_click(move || controller.with_mut(MenuController::toggle));
        })
        .menu_content(move |menu| {
            for (target, id, asset) in [
                (Page::Migration, "migration", filled::STORAGE_SVG),
                (Page::System, "system", filled::COMPUTER_SVG),
            ] {
                menu_item()
                    .menu(menu)
                    .label(tr(id))
                    .leading_icon(asset)
                    .selected(page.with(|page| page.as_ref() == Some(&target)))
                    .on_click(move || open(app, target.clone()));
            }
            menu_item()
                .menu(menu)
                .label(tr("language"))
                .leading_icon(filled::LANGUAGE_SVG)
                .on_click(switch_language);
            menu_item()
                .menu(menu)
                .label(tr("logout"))
                .leading_icon(filled::LOGOUT_SVG)
                .on_click(move || api::logout(app, None));
        });
}

const DESTINATIONS: [(Page, &str, Asset); 4] = [
    (Page::Overview, "overview", filled::DASHBOARD_SVG),
    (Page::Containers, "containers", filled::INVENTORY_2_SVG),
    (Page::Logs(LogSource::Daemon), "logs", filled::TERMINAL_SVG),
    (Page::Tasks, "tasks", filled::LIST_ALT_SVG),
];

fn current(page: &Page) -> Page {
    match page {
        Page::Detail(_) | Page::Config(_) | Page::Services(..) => Page::Containers,
        Page::Task(_) => Page::Tasks,
        Page::Logs(_) => Page::Logs(LogSource::Daemon),
        _ => page.clone(),
    }
}

#[tessera]
fn sidebar(app: App, page: Page) {
    let colors = use_context::<MaterialTheme>().unwrap().get().color_scheme;
    column()
        .modifier(
            Modifier::new()
                .width(Dp(202.0))
                .fill_max_height()
                .background(colors.surface_container_lowest)
                .padding_all(Dp(14.0)),
        )
        .children(move || {
            let current = current(&page);
            for (target, id, asset) in DESTINATIONS {
                let selected = current == target;
                let color = if selected {
                    colors.on_primary_container
                } else {
                    colors.on_surface_variant
                };
                button()
                    .text()
                    .modifier(Modifier::new().fill_max_width())
                    .color(if selected {
                        colors.primary_container
                    } else {
                        Color::TRANSPARENT
                    })
                    .accessibility_label(tr(id))
                    .on_click(move || open(app, target.clone()))
                    .child(move || {
                        row()
                            .modifier(Modifier::new().fill_max_width())
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .children(move || {
                                icon().painter(asset).size(Dp(21.0)).tint(color);
                                gap(14.0);
                                text(tr(id)).color(color).style(style(15.0, 550));
                            });
                    });
                gap(6.0);
            }
        });
}

#[tessera]
fn bottom(app: App, page: Page) {
    navigation_bar().content(move |_| {
        let current = current(&page);
        for (target, id, asset) in DESTINATIONS {
            navigation_bar_item()
                .label(tr(id))
                .icon(move || icon().painter(asset))
                .selected(current == target)
                .on_click(move || open(app, target.clone()));
        }
    });
}

#[tessera]
fn title(app: App, page: Page) {
    let name = match &page {
        Page::Overview => tr("overview"),
        Page::Containers => tr("containers"),
        Page::Detail(name) => name.clone(),
        Page::Config(None) => tr("create-config"),
        Page::Config(Some(name)) => format!("{} · {name}", tr("config")),
        Page::Services(name, _) => format!("{} · {name}", tr("services")),
        Page::Logs(_) => tr("logs"),
        Page::System => tr("system"),
        Page::Migration => tr("migration"),
        Page::Tasks => tr("tasks"),
        Page::Task(_) => tr("task"),
    };
    let colors = use_context::<MaterialTheme>().unwrap().get().color_scheme;
    let (notice, read_only) = app.with(|s| s.store).with(|s| (s.notice, s.read_only));
    row()
        .modifier(Modifier::new().fill_max_width().height(Dp(52.0)))
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .children(move || {
            if matches!(
                page,
                Page::Detail(_) | Page::Task(_) | Page::Config(_) | Page::Services(..)
            ) {
                let parent = match &page {
                    Page::Services(name, _) => Page::Detail(name.clone()),
                    _ => current(&page),
                };
                icon_button()
                    .icon(filled::ARROW_BACK_SVG)
                    .accessibility_label(tr("back"))
                    .on_click(move || open(app, parent.clone()));
            }
            text(name.clone())
                .style(style(24.0, 600))
                .single_line(true)
                .modifier(Modifier::new().weight(1.0));
            if read_only {
                text(tr("read-only"))
                    .style(style(13.0, 500))
                    .color(colors.primary);
            }
            let page = page.clone();
            icon_button()
                .icon(filled::REFRESH_SVG)
                .accessibility_label(tr("refresh"))
                .on_click(move || open(app, page.clone()));
        });
    if let Some(id) = notice {
        text(tr(id)).color(colors.error).style(style(14.0, 500));
    }
    spacer().modifier(Modifier::new().height(Dp(8.0)));
}
