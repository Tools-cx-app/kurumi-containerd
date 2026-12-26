// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use serde_json::{Value, json};
use tessera_components::{
    alignment::CrossAxisAlignment,
    column::column,
    md3::{
        button::button,
        dialog::{basic_dialog, dialog},
        icon_button::icon_button,
        lazy_list::lazy_column,
        material_icons::filled,
        switch::switch,
        tabs::{tab, tabs},
        text::text,
        text_field::{TextFieldLineLimit, text_field},
        theme::MaterialTheme,
    },
    row::row,
};
use tessera_foundation::modifier::ModifierExt as _;
use tessera_ui::{Dp, Modifier, State, key, remember, tessera, use_context};

use crate::{
    api::{
        App,
        config::{self, Action, Draft, Editor, Section},
    },
    components::{card, gap, label, style, tr},
    res::I18N,
    state::Store,
};

const SECTIONS: [(Section, &str); 6] = [
    (Section::General, "general"),
    (Section::Network, "network-settings"),
    (Section::Mounts, "mounts"),
    (Section::Devices, "devices"),
    (Section::Resources, "resources"),
    (Section::Json, "json"),
];

fn edit_text(app: App, apply: impl FnOnce(&mut Draft)) {
    app.with_mut(|session| {
        if !editable(session.store) {
            return;
        }
        apply(&mut session.draft);
        if session.store.with(|s| {
            s.editor
                .as_ref()
                .is_some_and(|e| e.valid || e.error.is_some())
        }) {
            session
                .store
                .with_mut(|s| s.editor.as_mut().unwrap().changed());
        }
    });
}

fn change(app: App, apply: impl FnOnce(&mut Editor, &mut Draft)) {
    app.with_mut(|session| {
        session.store.with_mut(|s| {
            if let Some(editor) = &mut s.editor
                && !editor.busy
                && !s.read_only
            {
                editor.changed();
                apply(editor, &mut session.draft);
            }
        })
    });
}

#[tessera]
pub fn editor(app: App) {
    let store = app.with(|s| s.store);
    let Some((section, generation)) =
        store.with(|s| s.editor.as_ref().map(|e| (e.section, e.generation)))
    else {
        if store.with(|s| s.notice.is_none()) {
            label(tr("loading"));
        }
        return;
    };
    let selected = SECTIONS
        .iter()
        .position(|(value, _)| *value == section)
        .unwrap();
    tabs(selected)
        .modifier(Modifier::new().fill_max_width())
        .scrollable(true)
        .edge_padding(Dp(0.0))
        .tab_padding(Dp(10.0))
        .on_select(move |i| {
            app.with_mut(|session| {
                store.with_mut(|s| {
                    if let Some(editor) = &mut s.editor {
                        editor.switch(SECTIONS[i].0, &mut session.draft);
                    }
                })
            })
        })
        .content(|row| {
            for (_, id) in SECTIONS {
                tab(row).label(tr(id));
            }
        });
    gap(12.0);
    key(generation, || {
        if section == Section::Json {
            let input = text_field()
                .outlined()
                .line_limit(TextFieldLineLimit::MultiLine)
                .modifier(Modifier::new().weight(1.0).fill_max_width())
                .font_size(Dp(14.0))
                .controller(app.with(|s| s.draft.json))
                .accessibility_label(tr("json"))
                .read_only(!editable(store));
            // Tessera can edit multiline text in place with its default callback.
            // Intercept just the first change after a validation result.
            if store.with(|s| {
                s.editor
                    .as_ref()
                    .is_some_and(|editor| editor.valid || editor.error.is_some())
            }) {
                input.on_change(move |value| {
                    store.with_mut(|s| {
                        if let Some(editor) = &mut s.editor {
                            editor.changed();
                        }
                    });
                    value
                });
            }
        } else {
            form(app, section);
        }
    });
    controls(app);
}

fn editable(store: State<Store>) -> bool {
    store.with(|s| !s.read_only && s.editor.as_ref().is_some_and(|e| !e.busy))
}

#[derive(Clone, Copy, PartialEq)]
enum Group {
    Container,
    Network,
    Port(usize),
    Mount(usize),
    Android,
    Resources,
}

impl Group {
    fn get(self, container: &Value) -> &Value {
        match self {
            Self::Container => container,
            Self::Network => &container["network_options"],
            Self::Port(i) => &container["network_options"]["ports"][i],
            Self::Mount(i) => &container["mounts"][i],
            Self::Android => &container["android"],
            Self::Resources => &container["resources"],
        }
    }

    fn set(self, draft: &mut Draft, name: &str, value: Value) {
        let container = &mut draft.value["container"];
        let object = match self {
            Self::Container => container,
            Self::Network => &mut container["network_options"],
            Self::Port(i) => &mut container["network_options"]["ports"][i],
            Self::Mount(i) => &mut container["mounts"][i],
            Self::Android => &mut container["android"],
            Self::Resources => &mut container["resources"],
        };
        if value.is_null() {
            if let Some(map) = object.as_object_mut() {
                map.remove(name);
            }
        } else {
            object[name] = value;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Number,
    Dns,
    Toggle,
    Protocol,
}
type Field = (&'static str, &'static str, Kind);

#[tessera]
fn field(app: App, group: Group, spec: Field) {
    let store = app.with(|s| s.store);
    let (name, id, kind) = spec;
    let title = tr(id);
    let value = app.with(|s| group.get(&s.draft.value["container"])[name].clone());
    let enabled = editable(store)
        && !(name == "name" && store.with(|s| s.editor.as_ref().unwrap().existing().is_some()));
    if matches!(kind, Kind::Toggle | Kind::Protocol) {
        let checked = value == true || value == "udp";
        row()
            .modifier(Modifier::new().fill_max_width())
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .children(move || {
                text(title.clone())
                    .style(style(15.0, 500))
                    .modifier(Modifier::new().weight(1.0));
                switch(checked)
                    .enabled(enabled)
                    .accessibility_label(title.clone())
                    .on_toggle(move |checked| {
                        let value = if kind == Kind::Protocol {
                            json!(if checked { "udp" } else { "tcp" })
                        } else {
                            json!(checked)
                        };
                        change(app, |_, draft| group.set(draft, name, value));
                    });
            });
    } else {
        let initial = match value {
            Value::String(text) => text,
            Value::Null => String::new(),
            Value::Array(values) if kind == Kind::Dns => values
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            other => other.to_string(),
        };
        text_field()
            .outlined()
            .label(title.clone())
            .accessibility_label(title)
            .read_only(!enabled)
            .modifier(Modifier::new().fill_max_width())
            .initial_text(initial)
            .on_change(move |text| {
                let value = match kind {
                    Kind::Dns => json!(
                        text.split([',', ' ', '\n'])
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                    ),
                    _ if text.is_empty() => Value::Null,
                    Kind::Number => text
                        .parse::<u64>()
                        .map_or_else(|_| json!(text), Value::from),
                    _ => json!(text),
                };
                edit_text(app, |draft| group.set(draft, name, value));
                text
            });
    }
}

#[tessera]
fn form(app: App, section: Section) {
    let store = app.with(|s| s.store);
    use Kind::{Dns, Number, Text, Toggle};
    let list = lazy_column()
        .modifier(Modifier::new().weight(1.0).fill_max_width())
        .item_spacing(Dp(12.0));
    let (group, fields): (Group, &[Field]) = match section {
        Section::General => (
            Group::Container,
            &[
                ("name", "container-name", Text),
                ("rootfs", "rootfs-dir", Text),
                ("rootfs_image", "rootfs-image", Text),
                ("hostname", "hostname", Text),
                ("init", "init-path", Text),
                ("foreground", "foreground-mode", Toggle),
                ("volatile", "volatile", Toggle),
            ],
        ),
        Section::Network => {
            list.item(move || network_mode(app));
            (
                Group::Network,
                &[
                    ("address", "address", Text),
                    ("gateway", "gateway-address", Text),
                    ("prefix", "prefix", Number),
                    ("bridge", "bridge", Text),
                    ("gateway_bridge", "gateway-bridge", Text),
                    ("dns", "dns", Dns),
                ],
            )
        }
        Section::Devices => (
            Group::Android,
            &[
                ("storage", "android-storage", Toggle),
                ("gpu", "gpu", Toggle),
                ("binder", "binder", Toggle),
                ("termux_x11", "x11", Toggle),
                ("virgl", "virgl", Toggle),
                ("pulse_audio", "pulse", Toggle),
                ("selinux_permissive", "selinux", Toggle),
            ],
        ),
        Section::Resources => (
            Group::Resources,
            &[
                ("memory_bytes", "memory-limit", Number),
                ("cpu_quota", "cpu-quota", Number),
                ("cpu_period", "cpu-period", Number),
                ("pids", "pid-limit", Number),
            ],
        ),
        Section::Mounts | Section::Json => (Group::Container, &[]),
    };
    for &spec in fields {
        list.item_with_key(spec.0, move || field(app, group, spec));
    }
    if matches!(
        section,
        Section::Network | Section::Mounts | Section::Devices
    ) {
        let ports = section == Section::Network;
        let count = app.with(|s| {
            let container = &s.draft.value["container"];
            let entries = if ports {
                &container["network_options"]["ports"]
            } else {
                &container["mounts"]
            };
            entries.as_array().map_or(0, Vec::len)
        });
        if section != Section::Devices {
            list.items_with_key(count, |i| i, move |i| binding(app, i, ports));
        }
        list.item(move || {
            button()
                .tonal()
                .enabled(editable(store))
                .modifier(Modifier::new().fill_max_width())
                .on_click(move || {
                    change(app, |editor, draft| {
                        let container = &mut draft.value["container"];
                        let (rows, item) = match section {
                            Section::Network => (
                                &mut container["network_options"]["ports"],
                                json!({"protocol":"tcp"}),
                            ),
                            Section::Devices => (
                                &mut container["mounts"],
                                json!({"source":"/dev/","target":"/dev/"}),
                            ),
                            _ => (&mut container["mounts"], json!({})),
                        };
                        if rows.is_null() {
                            *rows = json!([]);
                        }
                        rows.as_array_mut().unwrap().push(item);
                        if section == Section::Devices {
                            editor.switch(Section::Mounts, draft);
                        }
                    })
                })
                .child(move || {
                    text(tr(match section {
                        Section::Network => "add-port",
                        Section::Devices => "add-device",
                        _ => "add-mount",
                    }))
                });
        });
    }
}

#[tessera]
fn network_mode(app: App) {
    const MODES: [&str; 5] = ["host", "none", "nat", "gateway", "dhcp"];
    let selected = app.with(|s| {
        let mode = &s.draft.value["container"]["network"];
        MODES.iter().position(|name| mode == name).unwrap_or(0)
    });
    tabs(selected)
        .scrollable(true)
        .modifier(Modifier::new().fill_max_width())
        .edge_padding(Dp(0.0))
        .tab_padding(Dp(10.0))
        .on_select(move |i| {
            change(app, |_, draft| {
                Group::Container.set(draft, "network", json!(MODES[i]))
            })
        })
        .content(|row| {
            for mode in MODES {
                tab(row).label(mode);
            }
        });
}

#[tessera]
fn binding(app: App, index: usize, ports: bool) {
    let store = app.with(|s| s.store);
    let group = if ports {
        Group::Port(index)
    } else {
        Group::Mount(index)
    };
    column()
        .modifier(card(
            use_context::<MaterialTheme>().unwrap().get().color_scheme,
        ))
        .children(move || {
            let fields = if ports {
                [
                    ("host", "host-port", Kind::Number),
                    ("container", "container-port", Kind::Number),
                    ("protocol", "udp", Kind::Protocol),
                ]
            } else {
                [
                    ("source", "mount-source", Kind::Text),
                    ("target", "mount-target", Kind::Text),
                    ("read_only", "read-only", Kind::Toggle),
                ]
            };
            for spec in fields {
                key(spec.0, || field(app, group, spec));
                gap(8.0);
            }
            button()
                .text()
                .enabled(editable(store))
                .on_click(move || {
                    change(app, |editor, draft| {
                        let container = &mut draft.value["container"];
                        let rows = if ports {
                            &mut container["network_options"]["ports"]
                        } else {
                            &mut container["mounts"]
                        };
                        rows.as_array_mut().unwrap().remove(index);
                        editor.generation += 1;
                    })
                })
                .child(|| text(tr("remove")));
        });
}

#[tessera]
fn controls(app: App) {
    let store = app.with(|s| s.store);
    let confirm = remember(|| false);
    let (existing, busy, error, valid) = store.with(|s| {
        let editor = s.editor.as_ref().unwrap();
        (
            editor.existing().map(str::to_owned),
            editor.busy,
            editor.error.clone(),
            editor.valid,
        )
    });
    let active = store.with(|s| {
        s.containers
            .iter()
            .flatten()
            .any(|c| Some(&c.name) == existing.as_ref() && c.active)
    });
    let enabled = editable(store);
    let writable = enabled && !active;
    gap(10.0);
    if let Some(message) = error {
        text(message).style(style(14.0, 500)).color(
            use_context::<MaterialTheme>()
                .unwrap()
                .get()
                .color_scheme
                .error,
        );
    } else if busy {
        label(tr("working"));
    } else if valid {
        label(tr("valid-config"));
    } else if active {
        label(tr("stop-to-edit"));
    }
    let edit = existing.is_some();
    row()
        .modifier(Modifier::new().fill_max_width())
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .children(move || {
            if edit {
                icon_button()
                    .icon(filled::DELETE_SVG)
                    .enabled(writable)
                    .accessibility_label(tr("delete-config"))
                    .on_click(move || confirm.set(true));
            }
            button()
                .text()
                .enabled(enabled)
                .on_click(move || config::submit(app, Action::Validate))
                .child(|| text(tr("validate")));
            gap(8.0);
            button()
                .enabled(writable)
                .on_click(move || config::submit(app, Action::Save))
                .child(|| text(tr("save")));
        });
    if confirm.get()
        && let Some(name) = existing
    {
        let title = I18N.format("confirm-delete-config", [("name", name.into())]);
        dialog(move || confirm.set(false))
            .accessibility_label(title.clone())
            .content(move || {
                basic_dialog()
                    .headline(title.clone())
                    .dismiss_button(move || {
                        button()
                            .text()
                            .on_click(move || confirm.set(false))
                            .child(|| text(tr("cancel")));
                    })
                    .confirm_button(move || {
                        button()
                            .enabled(writable)
                            .color(
                                use_context::<MaterialTheme>()
                                    .unwrap()
                                    .get()
                                    .color_scheme
                                    .error,
                            )
                            .on_click(move || {
                                confirm.set(false);
                                config::submit(app, Action::Delete);
                            })
                            .child(|| text(tr("delete-config")));
                    });
            });
    }
}
