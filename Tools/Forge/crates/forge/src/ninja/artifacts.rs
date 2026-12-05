// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{
    Action, BuildPlan, GENERATED_DIRECTORY, Operation, alias, ownership_key, validate_owned,
};
use crate::Result;

pub(super) struct ActionGraph<'a> {
    plan: &'a BuildPlan,
    producers: HashMap<&'a Path, usize>,
}

pub(super) struct ReadyActions {
    pending: Vec<usize>,
    consumers: Vec<Vec<usize>>,
    ready: Vec<usize>,
}

impl ReadyActions {
    fn new(pending: Vec<usize>, consumers: Vec<Vec<usize>>) -> Self {
        let ready = (0..pending.len())
            .filter(|&index| pending[index] == 0)
            .collect();
        Self {
            pending,
            consumers,
            ready,
        }
    }

    pub(super) fn take_ready(&mut self) -> Option<usize> {
        self.ready.pop()
    }

    pub(super) fn defer(&mut self, actions: impl IntoIterator<Item = usize>) {
        self.ready.extend(actions);
    }

    pub(super) fn finish(&mut self, index: usize) {
        for &consumer in &self.consumers[index] {
            self.pending[consumer] -= 1;
            if self.pending[consumer] == 0 {
                self.ready.push(consumer);
            }
        }
    }

    fn blocked(&self, index: usize) -> bool {
        self.pending[index] != 0
    }
}

impl<'a> ActionGraph<'a> {
    pub(super) fn new(plan: &'a BuildPlan) -> Self {
        let producers = plan
            .actions
            .iter()
            .enumerate()
            .flat_map(|(index, action)| {
                action
                    .outputs
                    .iter()
                    .map(move |path| (path.as_path(), index))
            })
            .collect();
        Self { plan, producers }
    }

    pub(super) fn producer(&self, output: &Path) -> Option<usize> {
        self.producers.get(output).copied()
    }

    pub(super) fn content_inputs(&self, index: usize) -> impl Iterator<Item = &'a PathBuf> + Clone {
        let action = &self.plan.actions[index];
        action.inputs.iter().chain(&action.implicit)
    }

    pub(super) fn order_only_inputs(&self, index: usize) -> impl Iterator<Item = &'a PathBuf> {
        let action = &self.plan.actions[index];
        action.order_only.iter().chain(
            action
                .outputs
                .first()
                .and_then(|output| self.plan.dyndeps.get(output)),
        )
    }

    pub(super) fn inputs(&self, index: usize) -> impl Iterator<Item = &'a PathBuf> {
        self.content_inputs(index)
            .chain(self.order_only_inputs(index))
    }

    pub(super) fn selected_actions(&self, targets: &[&str]) -> Vec<usize> {
        let aliases = self.aliases();
        let mut pending: Vec<_> = if targets.is_empty() {
            self.plan.targets.values().flatten().collect()
        } else {
            targets
                .iter()
                .filter_map(|name| self.plan.targets.get(*name))
                .flatten()
                .collect()
        };
        let mut visited = HashSet::new();
        let mut selected = Vec::new();
        let mut actions = vec![false; self.plan.actions.len()];
        while let Some(path) = pending.pop() {
            if !visited.insert(path) {
                continue;
            }
            if let Some(index) = self.producer(path) {
                if !actions[index] {
                    actions[index] = true;
                    selected.push(index);
                    pending.extend(self.inputs(index));
                }
            } else if let Some(inputs) = aliases
                .get(path)
                .copied()
                .or_else(|| self.plan.header_orders.get(path))
            {
                pending.extend(inputs);
            }
        }
        selected
    }

    fn aliases(&self) -> HashMap<PathBuf, &'a Vec<PathBuf>> {
        self.plan
            .targets
            .iter()
            .map(|(name, paths)| (alias(name), paths))
            .collect()
    }

    pub(super) fn ready_selected(&self, selected: &[usize]) -> Result<ReadyActions> {
        let count = self.plan.actions.len();
        let mut pending = vec![usize::MAX; count];
        let mut consumers = vec![Vec::new(); count];
        let mut seen = vec![usize::MAX; count];
        let aliases = self.aliases();
        for &index in selected {
            let action = &self.plan.actions[index];
            if self.plan.dyndeps.contains_key(&action.outputs[0]) {
                return Err(format!(
                    "{}: native execution does not yet support dynamic dependencies",
                    action.owner
                )
                .into());
            }
            pending[index] = 0;
            let mut paths: Vec<_> = self.inputs(index).collect();
            let mut expanded = HashSet::new();
            while let Some(path) = paths.pop() {
                if let Some(producer) = self.producer(path) {
                    if seen[producer] != index {
                        seen[producer] = index;
                        pending[index] += 1;
                        consumers[producer].push(index);
                    }
                } else if expanded.insert(path)
                    && let Some(inputs) = aliases
                        .get(path)
                        .copied()
                        .or_else(|| self.plan.header_orders.get(path))
                {
                    paths.extend(inputs);
                }
            }
        }
        Ok(ReadyActions::new(pending, consumers))
    }

    fn ready_actions(&self) -> Result<ReadyActions> {
        let count = self.plan.actions.len();
        let mut pending = vec![0; count];
        let mut consumers = vec![Vec::new(); count];
        let mut last_consumer = vec![usize::MAX; count];
        for (index, action) in self.plan.actions.iter().enumerate() {
            for input in self.inputs(index) {
                if input.is_absolute() {
                    continue;
                }
                if let Some(producer) = self.producer(input) {
                    if last_consumer[producer] != index {
                        // Several inputs can be outputs of the same generator invocation.
                        last_consumer[producer] = index;
                        pending[index] += 1;
                        consumers[producer].push(index);
                    }
                } else if [GENERATED_DIRECTORY, super::INTERMEDIATE_DIRECTORY, "bin"]
                    .iter()
                    .any(|dir| input.starts_with(dir))
                    && !self.plan.files.contains_key(input)
                {
                    return Err(format!(
                        "{}: {} needs {} which has no producer",
                        action.owner,
                        action.description,
                        input.display()
                    )
                    .into());
                }
            }
        }
        Ok(ReadyActions::new(pending, consumers))
    }
}

impl BuildPlan {
    pub fn validate_build_tools(&self, targets: &[&str]) -> Result<()> {
        let missing_tool = |action: &Action| match action.operation {
            Operation::Ispc if !action.program.is_absolute() => Some((
                "ISPC to compile",
                "Install ISPC 1.32 or later and add it to PATH.",
            )),
            Operation::Runpath if action.program.as_os_str() == "patchelf" => Some((
                "patchelf to set the ELF RUNPATH for",
                "Install patchelf and add it to PATH.",
            )),
            _ => None,
        };
        if !self
            .actions
            .iter()
            .any(|action| missing_tool(action).is_some())
        {
            return Ok(());
        }
        for index in ActionGraph::new(self).selected_actions(targets) {
            let action = &self.actions[index];
            if let Some((requirement, guidance)) = missing_tool(action) {
                return Err(format!(
                    "{} requires {requirement} {}. {guidance}",
                    action.owner, action.description
                )
                .into());
            }
        }
        Ok(())
    }

    /// Verify artifact ownership and static producer paths. Ninja checks additional
    /// dependencies when it loads a dyndep file.
    pub fn validate_artifacts(&self) -> Result<()> {
        let mut owners = HashMap::new();
        for path in self.files.keys() {
            validate_owned(path)?;
            if owners
                .insert(ownership_key(path)?, "graph generation")
                .is_some()
            {
                return Err(format!("duplicate generated path {}", path.display()).into());
            }
        }
        for action in &self.actions {
            if action.outputs.is_empty() {
                return Err(format!(
                    "{}: action {} has no output",
                    action.owner, action.description
                )
                .into());
            }
            for path in &action.outputs {
                validate_owned(path)?;
                if let Some(previous) = owners.insert(ownership_key(path)?, &action.owner) {
                    return Err(format!(
                        "output {} produced by {previous} and {}",
                        path.display(),
                        action.owner
                    )
                    .into());
                }
            }
        }
        let graph = ActionGraph::new(self);
        for (output, dyndep) in &self.dyndeps {
            if graph
                .producer(output)
                .is_none_or(|index| self.actions[index].outputs.first() != Some(output))
            {
                return Err(format!(
                    "dyndep {} has no consuming action for {}",
                    dyndep.display(),
                    output.display()
                )
                .into());
            }
            if dyndep.is_relative()
                && graph.producer(dyndep).is_none()
                && !self.files.contains_key(dyndep)
            {
                return Err(format!(
                    "dyndep {} for {} has no producer",
                    dyndep.display(),
                    output.display()
                )
                .into());
            }
        }
        let mut ready = graph.ready_actions()?;
        while let Some(done) = ready.take_ready() {
            ready.finish(done);
        }
        if let Some(mut node) = (0..self.actions.len()).find(|&index| ready.blocked(index)) {
            let mut chain = Vec::new();
            loop {
                if let Some(start) = chain.iter().position(|&index| index == node) {
                    chain.push(node);
                    let cycle: Vec<_> = chain[start..]
                        .iter()
                        .map(|&i: &usize| self.actions[i].outputs[0].display().to_string())
                        .collect();
                    return Err(format!("build action cycle: {}", cycle.join(" -> ")).into());
                }
                chain.push(node);
                node = graph
                    .inputs(node)
                    .filter_map(|path| graph.producer(path))
                    .find(|&i| ready.blocked(i))
                    .unwrap();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn action(output: &str, input: &str) -> Action {
        Action {
            owner: "Example".into(),
            operation: Operation::Copy,
            description: output.into(),
            program: "copy".into(),
            arguments: Default::default(),
            outputs: vec![output.into()],
            inputs: vec![input.into()],
            implicit: Vec::new(),
            order_only: Vec::new(),
        }
    }

    #[test]
    fn reports_missing_producers_and_the_artifact_cycle() {
        let mut plan = BuildPlan::default();
        plan.actions
            .push(action("Generated/first.h", "Generated/second.h"));
        let error = plan.validate_artifacts().unwrap_err().to_string();
        assert!(
            error.contains("Generated/second.h") && error.contains("no producer"),
            "{error}"
        );
        plan.actions
            .push(action("Generated/second.h", "Generated/first.h"));
        let error = plan.validate_artifacts().unwrap_err().to_string();
        assert!(
            error.contains("Generated/first.h -> Generated/second.h -> Generated/first.h"),
            "{error}"
        );
    }

    #[test]
    fn generated_files_and_actions_cannot_own_the_same_output() {
        let mut plan = BuildPlan::default();
        plan.files.insert("Generated/shared.h".into(), Vec::new());
        plan.actions.push(action("Generated/shared.h", "input"));
        let error = plan.validate_artifacts().unwrap_err().to_string();
        assert!(
            error.contains("produced by graph generation and Example"),
            "{error}"
        );
    }

    #[test]
    fn action_selection_preserves_order_only_edges_and_deduplicates_producers() -> Result<()> {
        let mut plan = BuildPlan::default();
        let mut generator = action("Generated/first.h", "input");
        generator.outputs.push("Generated/second.h".into());
        plan.actions.push(generator);
        plan.actions
            .push(action("Intermediate/compile.dd", "source.cpp"));
        let mut compile = action("Intermediate/source.obj", "source.cpp");
        compile.implicit.push("Generated/first.h".into());
        compile.order_only.push("Generated/second.h".into());
        plan.actions.push(compile);
        plan.dyndeps.insert(
            "Intermediate/source.obj".into(),
            "Intermediate/compile.dd".into(),
        );
        plan.targets
            .insert("Example".into(), vec!["Intermediate/source.obj".into()]);

        let graph = ActionGraph::new(&plan);
        let mut selected = graph.selected_actions(&["Example"]);
        selected.sort_unstable();
        assert_eq!(selected, [0, 1, 2]);
        assert!(
            graph
                .content_inputs(2)
                .eq([Path::new("source.cpp"), Path::new("Generated/first.h")])
        );
        assert!(graph.order_only_inputs(2).eq([
            Path::new("Generated/second.h"),
            Path::new("Intermediate/compile.dd")
        ]));

        let mut ready = graph.ready_actions()?;
        assert_eq!(ready.take_ready(), Some(1));
        assert_eq!(ready.take_ready(), Some(0));
        ready.finish(1);
        assert_eq!(ready.take_ready(), None);
        ready.finish(0);
        assert_eq!(ready.take_ready(), Some(2));
        Ok(())
    }

    #[test]
    fn missing_ispc_only_blocks_builds_that_reach_an_ispc_action() -> Result<()> {
        let mut plan = BuildPlan::default();
        let mut kernel = action("Intermediate/kernel.o", "kernel.ispc");
        kernel.owner = "Kernel".into();
        kernel.description = "kernel.ispc".into();
        kernel.operation = Operation::Ispc;
        kernel.program = "ispc".into();
        kernel.outputs.push("Generated/kernel.h".into());
        plan.actions.push(kernel);
        let mut probe = action("bin/probe", "probe.cpp");
        probe.order_only.push("Generated/headers".into());
        plan.actions.push(probe);
        plan.header_orders.insert(
            "Generated/headers".into(),
            vec!["Generated/kernel.h".into()],
        );
        plan.targets
            .insert("Kernel".into(), vec!["Intermediate/kernel.o".into()]);
        plan.targets
            .insert("Probe".into(), vec!["bin/probe".into()]);
        plan.targets
            .insert("Application".into(), vec![alias("Probe")]);
        plan.targets
            .insert("Unrelated".into(), vec!["input.txt".into()]);

        plan.validate_build_tools(&["Unrelated"])?;
        for targets in [&[][..], &["Application"][..]] {
            let error = plan.validate_build_tools(targets).unwrap_err().to_string();
            assert!(
                error.contains("Kernel requires ISPC to compile kernel.ispc"),
                "{error}"
            );
        }
        plan.actions[0].program = std::env::current_exe()?;
        plan.validate_build_tools(&["Application"])?;
        Ok(())
    }

    #[test]
    fn missing_patchelf_only_blocks_builds_that_relocate_elf_binaries() -> Result<()> {
        let mut plan = BuildPlan::default();
        let mut deployment = action("bin/plugins/libexample.so", "packages/libexample.so");
        deployment.owner = "Example".into();
        deployment.description = "bin/plugins/libexample.so".into();
        deployment.operation = Operation::Runpath;
        deployment.program = "patchelf".into();
        plan.actions.push(deployment);
        plan.targets
            .insert("Example".into(), vec!["bin/plugins/libexample.so".into()]);
        plan.targets
            .insert("Application".into(), vec![alias("Example")]);
        plan.targets
            .insert("Unrelated".into(), vec!["input.txt".into()]);

        plan.validate_build_tools(&["Unrelated"])?;
        for targets in [&[][..], &["Application"][..]] {
            let error = plan.validate_build_tools(targets).unwrap_err().to_string();
            assert!(
                error.contains("Example requires patchelf to set the ELF RUNPATH"),
                "{error}"
            );
        }
        plan.actions[0].program = std::env::current_exe()?;
        plan.validate_build_tools(&["Application"])?;
        Ok(())
    }
}
