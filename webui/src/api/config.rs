// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tessera_components::md3::text_input::TextInputController;
use tessera_ui::{Dp, State, spawn_local};

use super::{
    App,
    client::{Client, Error, Result},
    open, report,
};
use crate::{components::tr, state::Page};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    General,
    Network,
    Mounts,
    Devices,
    Resources,
    Json,
}

// Text fields own their displayed text. Keeping the draft in the model lets
// each keystroke update just that field until validation or a section change.
pub struct Draft {
    pub value: Value,
    pub json: State<TextInputController>,
}

pub(super) fn json_controller() -> TextInputController {
    TextInputController::new(Dp(14.0), None)
}

impl Draft {
    pub(super) fn clear(&mut self) {
        self.value = Value::Null;
        self.json.set(json_controller());
    }
}

pub struct Editor {
    previous: Option<Value>,
    pub section: Section,
    pub generation: usize,
    pub busy: bool,
    pub valid: bool,
    pub error: Option<String>,
}

impl Editor {
    pub fn existing(&self) -> Option<&str> {
        self.previous.as_ref()?["container"]["name"].as_str()
    }

    pub fn changed(&mut self) {
        self.valid = false;
        self.error = None;
    }

    pub fn switch(&mut self, section: Section, draft: &mut Draft) {
        if self.section == section || self.busy {
            return;
        }
        if section == Section::Json {
            let source = serde_json::to_string_pretty(&draft.value).unwrap_or_default();
            draft.json.with_mut(|input| input.set_text(&source));
        } else if self.section == Section::Json {
            let source = draft.json.with(TextInputController::text);
            match serde_json::from_str::<Value>(&source) {
                Ok(value) if form_compatible(&value) => {
                    draft.value = value;
                    draft.json.with_mut(|input| input.set_text(""));
                }
                Ok(_) => {
                    self.error = Some(tr("config-shape"));
                    return;
                }
                Err(error) => {
                    self.error = Some(error.to_string());
                    return;
                }
            }
        }
        self.section = section;
        self.generation += 1;
    }

    fn name(&self, draft: &Draft, source: Option<&str>) -> std::result::Result<String, String> {
        let parsed;
        let value = if self.section == Section::Json && self.previous.is_none() {
            parsed = serde_json::from_str::<Value>(source.unwrap_or_default())
                .map_err(|e| e.to_string())?;
            &parsed
        } else {
            &draft.value
        };
        let name = self
            .existing()
            .or_else(|| value["container"]["name"].as_str())
            .unwrap_or_default();
        if !(1..=128).contains(&name.len())
            || matches!(name, "." | "..")
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        {
            return Err(tr("invalid-name"));
        }
        Ok(name.to_owned())
    }
}

// Only object/array shapes are required here. The server validates the actual
// schema and paths, including fields that are edited exclusively in JSON.
fn form_compatible(value: &Value) -> bool {
    let container = &value["container"];
    container.is_object()
        && ["network_options", "android", "resources"]
            .into_iter()
            .all(|key| container.get(key).is_none_or(Value::is_object))
        && [
            container.get("mounts"),
            container["network_options"].get("ports"),
        ]
        .into_iter()
        .flatten()
        .all(|rows| {
            rows.as_array()
                .is_some_and(|rows| rows.iter().all(Value::is_object))
        })
}

pub(super) async fn load(client: &Client, app: App, name: Option<String>) -> Result<()> {
    let previous: Option<Value> = match name {
        Some(name) => Some(client.get(&format!("configs/{name}")).await?),
        None => None,
    };
    let value = previous
        .clone()
        .unwrap_or_else(|| json!({"runtime":{}, "container":{"name":""}}));
    let mut editor = Editor {
        previous,
        section: Section::General,
        generation: 0,
        busy: false,
        valid: false,
        error: None,
    };
    app.with_mut(|s| {
        s.draft.value = value;
        if !form_compatible(&s.draft.value) {
            editor.switch(Section::Json, &mut s.draft);
        }
        s.store.with_mut(|s| s.editor = Some(editor));
    });
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Validate,
    Save,
    Delete,
}

#[derive(Deserialize)]
struct Validation {
    valid: bool,
    error: Option<String>,
}

#[derive(Serialize)]
struct Request<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    previous: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a str>,
}

impl Editor {
    fn request(
        &self,
        action: Action,
        draft: &Draft,
    ) -> std::result::Result<(&'static str, String, String), String> {
        let source = match (action, self.section) {
            (Action::Delete, _) => None,
            (_, Section::Json) => Some(draft.json.with(TextInputController::text)),
            _ => Some(draft.value.to_string()),
        };
        let source = source.as_deref();
        let name = self.name(draft, source)?;
        let mut path = format!("configs/{name}");
        let method = match action {
            Action::Delete if self.previous.is_none() => return Err(tr("missing")),
            Action::Delete => "DELETE",
            Action::Validate => {
                path.push_str("/validate");
                "POST"
            }
            Action::Save if self.previous.is_some() => "PUT",
            Action::Save => "POST",
        };
        let previous = self
            .previous
            .as_ref()
            .filter(|_| action != Action::Validate);
        let body =
            serde_json::to_string(&Request { source, previous }).map_err(|e| e.to_string())?;
        Ok((method, path, body))
    }
}

pub fn submit(app: App, action: Action) {
    app.with_mut(|session| {
        let Some(client) = session.client.clone() else {
            return;
        };
        let store = session.store;
        let request = store.with_mut(|s| {
            let editor = s.editor.as_mut()?;
            if editor.busy || s.read_only {
                return None;
            }
            s.notice = None;
            editor.changed();
            match editor.request(action, &session.draft) {
                Ok(request) => {
                    editor.busy = true;
                    Some(request)
                }
                Err(message) => {
                    editor.error = Some(message);
                    None
                }
            }
        });
        let Some((method, path, body)) = request else {
            return;
        };
        session.subscription = Some(spawn_local(async move {
            let result = client.json::<Validation>(method, &path, Some(&body)).await;
            store.with_mut(|s| {
                if let Some(editor) = &mut s.editor {
                    editor.busy = false;
                    if let Ok(validation) = &result {
                        editor.valid = validation.valid;
                        editor.error.clone_from(&validation.error);
                    }
                }
            });
            match result {
                Ok(validation) if validation.valid && action != Action::Validate => {
                    open(app, Page::Containers)
                }
                Err(Error("conflict")) => report(app, Error("config-conflict")),
                Err(error) => report(app, error),
                Ok(_) => (),
            }
        }));
    });
}
