// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use super::{
    Action, BuildPlan, GENERATED_DIRECTORY, Operation, alias, ownership_key, validate_owned,
};
use crate::Result;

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
        let producers: HashMap<_, _> = self
            .actions
            .iter()
            .flat_map(|action| action.outputs.iter().map(move |output| (output, action)))
            .collect();
        let aliases: HashMap<_, _> = self
            .targets
            .iter()
            .map(|(name, outputs)| (alias(name), outputs))
            .collect();
        let mut pending: Vec<_> = if targets.is_empty() {
            self.targets.values().flatten().collect()
        } else {
            targets
                .iter()
                .filter_map(|name| self.targets.get(*name))
                .flatten()
                .collect()
        };
        let mut visited = HashSet::new();
        while let Some(path) = pending.pop() {
            if !visited.insert(path) {
                continue;
            }
            if let Some(action) = producers.get(path) {
                if let Some((requirement, guidance)) = missing_tool(action) {
                    return Err(format!(
                        "{} requires {requirement} {}. {guidance}",
                        action.owner, action.description
                    )
                    .into());
                }
                pending.extend(self.action_inputs(action));
            } else if let Some(inputs) = aliases
                .get(path)
                .copied()
                .or_else(|| self.header_orders.get(path))
            {
                pending.extend(inputs);
            }
        }
        Ok(())
    }

    /// Verify artifact ownership and static producer paths. Ninja checks additional
    /// dependencies when it loads a dyndep file.
    pub fn validate_artifacts(&self) -> Result<()> {
        let mut producers = HashMap::new();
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
        for (index, action) in self.actions.iter().enumerate() {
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
                producers.insert(path.as_path(), index);
            }
        }
        for (output, dyndep) in &self.dyndeps {
            if producers
                .get(output.as_path())
                .is_none_or(|&index| self.actions[index].outputs.first() != Some(output))
            {
                return Err(format!(
                    "dyndep {} has no consuming action for {}",
                    dyndep.display(),
                    output.display()
                )
                .into());
            }
            if dyndep.is_relative()
                && !producers.contains_key(dyndep.as_path())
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
        let mut pending = vec![0; self.actions.len()];
        let mut consumers = vec![Vec::new(); self.actions.len()];
        let mut last_consumer = vec![usize::MAX; self.actions.len()];
        for (index, action) in self.actions.iter().enumerate() {
            for input in self.action_inputs(action) {
                if input.is_absolute() {
                    continue;
                }
                if let Some(&producer) = producers.get(input.as_path()) {
                    if last_consumer[producer] != index {
                        // Several inputs can be outputs of the same generator invocation.
                        last_consumer[producer] = index;
                        pending[index] += 1;
                        consumers[producer].push(index);
                    }
                } else if [GENERATED_DIRECTORY, super::INTERMEDIATE_DIRECTORY, "bin"]
                    .iter()
                    .any(|dir| input.starts_with(dir))
                    && !self.files.contains_key(input)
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
        let mut ready: Vec<_> = (0..pending.len()).filter(|&i| pending[i] == 0).collect();
        while let Some(done) = ready.pop() {
            for &consumer in &consumers[done] {
                pending[consumer] -= 1;
                if pending[consumer] == 0 {
                    ready.push(consumer);
                }
            }
        }
        if let Some(mut node) = pending.iter().position(|count| *count != 0) {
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
                let action = &self.actions[node];
                node = self
                    .action_inputs(action)
                    .filter_map(|path| producers.get(path.as_path()).copied())
                    .find(|&i| pending[i] != 0)
                    .unwrap();
            }
        }
        Ok(())
    }

    fn action_inputs<'a>(&'a self, action: &'a Action) -> impl Iterator<Item = &'a PathBuf> {
        action
            .inputs
            .iter()
            .chain(&action.implicit)
            .chain(&action.order_only)
            .chain(
                action
                    .outputs
                    .first()
                    .and_then(|output| self.dyndeps.get(output)),
            )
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
