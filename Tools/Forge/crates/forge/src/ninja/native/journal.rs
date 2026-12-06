// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{
    ActionRecord, BuildDirectory, NativeState, Result, STATE_FILE, validate_artifact, write_changed,
};

const JOURNAL_FILE: &str = "ActionJournal.jsonl";

#[derive(Deserialize, Serialize)]
pub(super) struct PendingAction {
    pub(super) outputs: Vec<PathBuf>,
    #[serde(default)]
    pub(super) stages_primary: bool,
    pub(super) additional_outputs: Vec<PathBuf>,
    pub(super) depfile: Option<PathBuf>,
}

#[derive(Deserialize, Serialize)]
enum Event {
    Start(PendingAction),
    Finish {
        output: PathBuf,
        record: Option<ActionRecord>,
    },
}

pub(super) struct ActionJournal {
    path: PathBuf,
    file: Option<File>,
    buffer: Vec<u8>,
    pending: BTreeMap<PathBuf, PendingAction>,
}

impl ActionJournal {
    pub(super) fn new(directory: &BuildDirectory) -> Result<Self> {
        Ok(Self {
            path: directory.checked(Path::new(JOURNAL_FILE))?,
            file: None,
            buffer: Vec::new(),
            pending: BTreeMap::new(),
        })
    }

    pub(super) fn recover(directory: &BuildDirectory) -> Result<()> {
        let mut journal = Self::new(directory)?;
        let file = match File::open(&journal.path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let path = directory.checked(Path::new(STATE_FILE))?;
        let mut state = NativeState::read(&path)?;
        let mut reader = BufReader::new(file);
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line)? != 0 {
            // A worker can only start after its entire start entry has been written.
            if !line.ends_with(b"\n") {
                break;
            }
            let event = serde_json::from_slice(&line)
                .map_err(|error| format!("{}: {error}", journal.path.display()))?;
            journal.apply(event, &mut state)?;
            line.clear();
        }
        drop(reader);
        journal.discard_pending(directory)?;
        write_changed(&path, &serde_json::to_vec(&state)?)?;
        fs::remove_file(&journal.path)?;
        Ok(())
    }

    fn apply(&mut self, event: Event, state: &mut NativeState) -> Result<()> {
        match event {
            Event::Start(action) => {
                let primary = action
                    .outputs
                    .first()
                    .ok_or("journal action has no outputs")?;
                state.records.remove(primary);
                if self.pending.insert(primary.clone(), action).is_some() {
                    return Err("journal action was already started".into());
                }
            }
            Event::Finish { output, record } => {
                let action = self
                    .pending
                    .remove(&output)
                    .ok_or("journal action was not started")?;
                if action.additional_outputs.is_empty() {
                    state.output_claims.remove(&output);
                } else {
                    state
                        .output_claims
                        .insert(output.clone(), action.additional_outputs);
                }
                if let Some(record) = record {
                    state.records.insert(output, record);
                }
            }
        }
        Ok(())
    }

    pub(super) fn start(&mut self, action: PendingAction, state: &mut NativeState) -> Result<()> {
        let entry = Event::Start(action);
        self.append(&entry)?;
        self.apply(entry, state)
    }

    pub(super) fn finish(
        &mut self,
        output: &Path,
        record: Option<ActionRecord>,
        state: &mut NativeState,
    ) -> Result<()> {
        let entry = Event::Finish {
            output: output.to_owned(),
            record,
        };
        self.append(&entry)?;
        self.apply(entry, state)
    }

    fn append(&mut self, entry: &Event) -> Result<()> {
        self.buffer.clear();
        serde_json::to_writer(&mut self.buffer, entry)?;
        self.buffer.push(b'\n');
        if self.file.is_none() {
            self.file = Some(File::create_new(&self.path)?);
        }
        self.file.as_mut().unwrap().write_all(&self.buffer)?;
        Ok(())
    }

    fn discard_pending(&self, directory: &BuildDirectory) -> Result<()> {
        for action in self.pending.values() {
            // An atomically published product is safe to keep even though its action must rerun.
            for path in action
                .outputs
                .iter()
                .skip(usize::from(action.stages_primary))
                .chain(&action.additional_outputs)
                .chain(&action.depfile)
            {
                validate_artifact(path)?;
                directory.remove(path)?;
            }
        }
        Ok(())
    }

    pub(super) fn commit(
        mut self,
        directory: &BuildDirectory,
        path: &Path,
        state: &NativeState,
    ) -> Result<()> {
        self.discard_pending(directory)?;
        write_changed(path, &serde_json::to_vec(state)?)?;
        if self.file.take().is_some() {
            fs::remove_file(self.path)?;
        }
        Ok(())
    }
}
