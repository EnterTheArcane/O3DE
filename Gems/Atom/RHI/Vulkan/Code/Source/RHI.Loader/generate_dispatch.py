#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

from argparse import ArgumentParser
from collections import defaultdict
from collections.abc import Iterable, Iterator
from dataclasses import dataclass
from enum import Enum
from functools import cache
from itertools import chain, groupby
from pathlib import Path
import re
from xml.etree.ElementTree import Element, parse

from jinja2 import Environment, FileSystemLoader, StrictUndefined


class Scope(Enum):
    GLOBAL = "GlobalDispatch"
    INSTANCE = "InstanceDispatch"
    DEVICE = "DeviceDispatch"


@dataclass(frozen=True, slots=True)
class Requirement:
    guard: str
    instance_extension: bool


@dataclass(frozen=True, slots=True)
class EntryPoint:
    symbol: str
    guard: str
    is_bootstrap: bool

    @property
    def member(self) -> str:
        return self.symbol.removeprefix("vk")


@dataclass(frozen=True, slots=True)
class DispatchTable:
    scope: Scope
    parameters: str
    resolver: str
    handle: str
    commands: tuple[EntryPoint, ...]

    def guarded_commands(self) -> Iterator[tuple[str, Iterator[EntryPoint]]]:
        ordered = sorted(self.commands, key=lambda entry: (entry.guard, entry.symbol))
        return groupby(ordered, key=lambda entry: entry.guard)


def vulkan_elements(
    elements: Iterable[Element], attribute: str = "api"
) -> Iterator[Element]:
    return (
        element
        for element in elements
        if "vulkan" in element.get(attribute, "vulkan").split(",")
    )


def macro_defined(symbol: str) -> str:
    prefix, separator, version = symbol.partition("_VERSION_")
    # The public headers combine the base, compute, and graphics features under one version macro.
    if separator and prefix in {"VK_BASE", "VK_COMPUTE", "VK_GRAPHICS"}:
        symbol = f"VK_VERSION_{version}"
    return f"defined({symbol})"


def dependency_guard(expression: str) -> str:
    operators = {"+": "&&", ",": "||"}

    def render_group(terms: list[str]) -> str:
        condition = terms[0]
        previous = ""
        for operator, operand in zip(terms[1::2], terms[2::2], strict=True):
            # Registry operators have equal precedence. Parenthesize an OR before appending an AND.
            if operator == "+" and previous == ",":
                condition = f"({condition})"
            condition += f" {operators[operator]} {operand}"
            previous = operator
        return f"({condition})"

    groups: list[list[str]] = [[]]
    for token in filter(None, map(str.strip, re.split(r"([+,()])", expression))):
        if token == "(":
            groups.append([])
        elif token == ")":
            if len(groups) == 1:
                raise ValueError(f"Unbalanced command dependency {expression!r}.")
            nested = render_group(groups.pop())
            groups[-1].append(nested)
        elif token in operators:
            groups[-1].append(token)
        elif re.fullmatch(r"VK_\w+", token):
            groups[-1].append(macro_defined(token))
        else:
            raise ValueError(f"Unsupported command dependency token {token!r}.")

    if len(groups) != 1:
        raise ValueError(f"Unbalanced command dependency {expression!r}.")
    return render_group(groups[0])


def read_requirements(registry: Element) -> dict[str, set[Requirement]]:
    platform_macros = {
        item.attrib["name"]: item.attrib["protect"]
        for item in registry.iterfind("platforms/platform")
    }
    features = vulkan_elements(registry.iterfind("feature"))
    extensions = vulkan_elements(registry.iterfind("extensions/extension"), "supported")
    requirements: dict[str, set[Requirement]] = defaultdict(set)

    for feature in chain(features, extensions):
        feature_macros = [feature.attrib["name"]]
        if platform := feature.get("platform"):
            feature_macros.append(platform_macros[platform])
        if (
            feature.get("provisional") == "true"
            and "VK_ENABLE_BETA_EXTENSIONS" not in feature_macros
        ):
            feature_macros.append("VK_ENABLE_BETA_EXTENSIONS")

        for section in vulkan_elements(feature.iterfind("require")):
            references = tuple(vulkan_elements(section.iterfind("command")))
            if not references:
                continue
            section_guards = [macro_defined(macro) for macro in feature_macros]
            if dependency := section.get("depends"):
                section_guards.append(dependency_guard(dependency))

            for reference in references:
                guards = section_guards + [
                    macro_defined(protect)
                    for element in (feature, section, reference)
                    if (protect := element.get("protect"))
                ]
                requirement = Requirement(
                    " && ".join(guards), feature.get("type") == "instance"
                )
                requirements[reference.attrib["name"]].add(requirement)

    return requirements


def build_tables(registry: Element) -> tuple[DispatchTable, ...]:
    handle_definitions = {
        handle.get("name") or handle.findtext("name"): handle
        for handle in registry.iterfind('types/type[@category="handle"]')
    }
    signatures = {
        command.get("name") or command.findtext("proto/name"): command
        for command in registry.iterfind("commands/command")
    }
    roots = {"VkInstance": Scope.INSTANCE, "VkDevice": Scope.DEVICE}

    @cache
    def handle_scope(name: str) -> Scope:
        if name in roots:
            return roots[name]
        handle = handle_definitions.get(name)
        if handle is None:
            return Scope.GLOBAL
        if alias := handle.get("alias"):
            return handle_scope(alias)
        # A dispatchable handle's parent can itself be nondispatchable, as with VkCommandPool.
        scopes = {handle_scope(parent) for parent in handle.attrib["parent"].split(",")}
        if len(scopes) != 1:
            raise ValueError(
                f"Dispatchable handle {name} has conflicting parent scopes."
            )
        return scopes.pop()

    @cache
    def signature_scope(symbol: str) -> Scope:
        signature = signatures[symbol]
        if alias := signature.get("alias"):
            return signature_scope(alias)
        return handle_scope(signature.findtext("param/type", ""))

    commands: dict[Scope, list[EntryPoint]] = {scope: [] for scope in Scope}
    for symbol, requirements in read_requirements(registry).items():
        # The Vulkan library provides the resolver used to load the global table.
        is_bootstrap = symbol == "vkGetInstanceProcAddr"
        if is_bootstrap:
            scope = Scope.GLOBAL
        # Instance extensions can expose commands that take device or queue handles.
        elif symbol == "vkGetDeviceProcAddr" or any(
            requirement.instance_extension for requirement in requirements
        ):
            scope = Scope.INSTANCE
        else:
            scope = signature_scope(symbol)

        conditions = sorted({requirement.guard for requirement in requirements})
        guard = " || ".join(f"({condition})" for condition in conditions)
        commands[scope].append(EntryPoint(symbol, guard, is_bootstrap=is_bootstrap))

    return (
        DispatchTable(
            Scope.GLOBAL,
            "PFN_vkGetInstanceProcAddr getInstanceProcAddr",
            "getInstanceProcAddr",
            "VK_NULL_HANDLE",
            tuple(commands[Scope.GLOBAL]),
        ),
        DispatchTable(
            Scope.INSTANCE,
            "VkInstance instance, PFN_vkGetInstanceProcAddr getInstanceProcAddr",
            "getInstanceProcAddr",
            "instance",
            tuple(commands[Scope.INSTANCE]),
        ),
        DispatchTable(
            Scope.DEVICE,
            "VkDevice device, PFN_vkGetDeviceProcAddr getDeviceProcAddr",
            "getDeviceProcAddr",
            "device",
            tuple(commands[Scope.DEVICE]),
        ),
    )


def render_files(tables: tuple[DispatchTable, ...]) -> tuple[str, str]:
    templates = Environment(
        loader=FileSystemLoader(Path(__file__).parent),
        undefined=StrictUndefined,
        trim_blocks=True,
        lstrip_blocks=True,
        keep_trailing_newline=True,
    )
    return (
        templates.get_template("Dispatch.h.jinja").render(tables=tables),
        templates.get_template("Dispatch.cpp.jinja").render(tables=tables),
    )


def main() -> None:
    parser = ArgumentParser()
    parser.add_argument("registry", type=Path)
    parser.add_argument("header", type=Path)
    parser.add_argument("source", type=Path)
    args = parser.parse_args()

    tables = build_tables(parse(args.registry).getroot())
    header, source = render_files(tables)
    for path, text in ((args.header, header), (args.source, source)):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
