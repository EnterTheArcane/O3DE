// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Result;
use crate::frontend::LinuxWindowManager;
use crate::ninja::Configuration;

pub(crate) const USER_FILE: &str = ".forgeconfig.user";

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorkspaceSettings {
    pub project: Option<PathBuf>,
    pub build: BuildSettings,
    pub android: AndroidSettings,
    pub linux: LinuxSettings,
    pub apple: AppleSettings,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct BuildSettings {
    pub configuration: Option<Configuration>,
    pub features: BTreeSet<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AndroidSettings {
    pub sdk_directory: Option<PathBuf>,
    pub ndk_directory: Option<PathBuf>,
    pub api: Option<u32>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LinuxSettings {
    pub window_manager: Option<LinuxWindowManager>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppleSettings {
    pub sign_identity: Option<String>,
}

#[derive(Clone)]
pub struct Override {
    pub key: String,
    pub value: String,
}

impl FromStr for Override {
    type Err = String;

    fn from_str(argument: &str) -> std::result::Result<Self, Self::Err> {
        let (key, value) = argument.split_once('=').ok_or("expected KEY=VALUE")?;
        if key.is_empty() {
            return Err("expected a setting name".into());
        }
        Ok(Self {
            key: key.replace('-', "_"),
            value: value.into(),
        })
    }
}

impl WorkspaceSettings {
    #[tracing::instrument(name = "workspace.settings", level = "debug", skip_all)]
    pub fn load(root: &Path, profile: Option<&Path>, overrides: &[Override]) -> Result<Self> {
        let workspace = root.join(crate::discovery::WORKSPACE_CONFIG);
        let user = root.join(USER_FILE);
        let files = std::iter::once(workspace.as_path())
            .chain(user.try_exists()?.then_some(user.as_path()))
            .chain(profile);
        let mut merged = serde_json::to_value(Self::default())?;
        for (file, layer) in crate::frontend::read_settings(files)? {
            Self::decode(&layer).map_err(|error| format!("{}: {error}", file.display()))?;
            overlay(&mut merged, layer);
        }
        for setting in overrides {
            apply_override(&mut merged, setting)
                .map_err(|error| format!("--set {}: {error}", setting.key))?;
        }
        Self::decode(&merged)
    }

    fn decode(value: &Value) -> Result<Self> {
        let settings = Self::deserialize(value)?;
        if settings
            .project
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err("project must be a path or registered project name".into());
        }
        for feature in &settings.build.features {
            if feature.is_empty()
                || !feature
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || b"_.-".contains(&ch))
            {
                return Err(format!("invalid build feature {feature:?}").into());
            }
        }
        if settings
            .apple
            .sign_identity
            .as_ref()
            .is_some_and(|identity| identity.trim().is_empty())
        {
            return Err("apple.sign_identity must not be empty".into());
        }
        for (name, path) in [
            ("android.sdk_directory", &settings.android.sdk_directory),
            ("android.ndk_directory", &settings.android.ndk_directory),
        ] {
            if path
                .as_ref()
                .is_some_and(|path| path.as_os_str().is_empty())
            {
                return Err(format!("{name} must not be empty").into());
            }
        }
        Ok(settings)
    }
}

fn overlay(base: &mut Value, layer: Value) {
    match (base, layer) {
        (Value::Object(base), Value::Object(layer)) => {
            for (name, value) in layer {
                overlay(base.entry(name).or_insert(Value::Null), value);
            }
        }
        (base, layer) => *base = layer,
    }
}

fn apply_override(merged: &mut Value, setting: &Override) -> Result<()> {
    let mut path = setting.key.split('.');
    let leaf = path.next_back().unwrap();
    let parent = path
        .try_fold(&mut *merged, |value, part| value.get_mut(part))
        .and_then(Value::as_object_mut)
        .ok_or("unknown setting")?;
    let previous = parent
        .get_mut(leaf)
        .filter(|value| !value.is_object())
        .ok_or("unknown setting")?;
    *previous = if setting.value == "null" {
        Value::Null
    } else {
        Value::String(setting.value.clone())
    };
    if let Err(error) = WorkspaceSettings::decode(merged) {
        let value = serde_json::from_str(&setting.value).map_err(|_| error)?;
        let leaf = setting
            .key
            .split('.')
            .fold(&mut *merged, |value, part| &mut value[part]);
        *leaf = value;
        WorkspaceSettings::decode(merged)?;
    }
    Ok(())
}
