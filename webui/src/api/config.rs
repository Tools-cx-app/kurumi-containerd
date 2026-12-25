use serde::Deserialize;
use serde_json::{Value, json};
use tessera_ui::{State, spawn_local};

use super::{
    App,
    client::{Client, Error, Result},
    open, report,
};
use crate::{
    components::tr,
    state::{Page, Store},
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    General,
    Network,
    Mounts,
    Devices,
    Resources,
    Json,
}

pub struct Editor {
    previous: Option<Value>,
    pub value: Value,
    pub source: String,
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

    pub fn switch(&mut self, section: Section) {
        if self.section == section || self.busy {
            return;
        }
        if section == Section::Json {
            self.source = serde_json::to_string_pretty(&self.value).unwrap_or_default();
        } else if self.section == Section::Json {
            match serde_json::from_str::<Value>(&self.source) {
                Ok(value) if form_compatible(&value) => self.value = value,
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

    fn draft(&self) -> std::result::Result<(String, String), String> {
        let source = if self.section == Section::Json {
            self.source.clone()
        } else {
            self.value.to_string()
        };
        let parsed: Value = serde_json::from_str(&source).map_err(|e| e.to_string())?;
        let name = self
            .existing()
            .or_else(|| parsed["container"]["name"].as_str())
            .unwrap_or_default();
        if !(1..=128).contains(&name.len())
            || matches!(name, "." | "..")
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        {
            return Err(tr("invalid-name"));
        }
        Ok((name.to_owned(), source))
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

pub(super) async fn load(client: &Client, store: State<Store>, name: Option<String>) -> Result<()> {
    let previous: Option<Value> = match name {
        Some(name) => Some(client.get(&format!("configs/{name}")).await?),
        None => None,
    };
    let value = previous
        .clone()
        .unwrap_or_else(|| json!({"runtime":{}, "container":{"name":""}}));
    let mut editor = Editor {
        previous,
        value,
        source: String::new(),
        section: Section::General,
        generation: 0,
        busy: false,
        valid: false,
        error: None,
    };
    if !form_compatible(&editor.value) {
        editor.switch(Section::Json);
    }
    store.with_mut(|s| s.editor = Some(editor));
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

impl Editor {
    fn request(
        &self,
        action: Action,
    ) -> std::result::Result<(&'static str, String, Value), String> {
        if action == Action::Delete {
            let name = self.existing().ok_or_else(|| tr("missing"))?;
            return Ok((
                "DELETE",
                format!("configs/{name}"),
                json!({"previous":self.previous}),
            ));
        }
        let (name, source) = self.draft()?;
        let path = format!("configs/{name}");
        if action == Action::Validate {
            Ok(("POST", format!("{path}/validate"), json!({"source":source})))
        } else if let Some(previous) = &self.previous {
            Ok(("PUT", path, json!({"previous":previous,"source":source})))
        } else {
            Ok(("POST", path, json!({"source":source})))
        }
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
            match editor.request(action) {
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
