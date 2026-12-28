/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "ModuleHeaders.h"

#include <clang/Basic/Diagnostic.h>
#include <clang/Basic/FileManager.h>
#include <clang/Basic/SourceManager.h>
#include <clang/Frontend/TextDiagnosticPrinter.h>
#include <clang/Lex/ModuleMapFile.h>
#include <llvm/Support/Path.h>

namespace ScanDeps
{
    llvm::IntrusiveRefCntPtr<llvm::vfs::FileSystem> CreateScanFileSystem(const std::vector<std::string>& moduleMaps)
    {
        clang::DiagnosticOptions options;
        clang::TextDiagnosticPrinter printer(llvm::errs(), options);
        clang::DiagnosticsEngine diagnostics(llvm::makeIntrusiveRefCnt<clang::DiagnosticIDs>(), options, &printer, false);
        auto files = llvm::makeIntrusiveRefCnt<clang::FileManager>(clang::FileSystemOptions{});
        clang::SourceManager sources(diagnostics, *files);
        auto imports = llvm::makeIntrusiveRefCnt<llvm::vfs::InMemoryFileSystem>();
        for (const auto& path : moduleMaps)
        {
            auto file = files->getFileRef(path);
            if (!file)
            {
                llvm::errs() << path << ": " << llvm::toString(file.takeError()) << "\n";
                return nullptr;
            }

            auto id = sources.createFileID(*file, {}, clang::SrcMgr::C_User);
            auto map = clang::modulemap::parseModuleMap(id, file->getDir(), sources, diagnostics, false, false, nullptr);
            if (!map || diagnostics.hasErrorOccurred())
            {
                return nullptr;
            }

            for (const auto& declaration : map->Decls)
            {
                const auto* module = std::get_if<clang::modulemap::ModuleDecl>(&declaration);
                if (!module || module->Id.size() != 1 || module->Explicit || module->Framework)
                {
                    llvm::errs() << path << ": expected a top-level named module\n";
                    return nullptr;
                }

                const std::string contents = "#pragma once\nimport " + module->Id.front().first + ";\n";
                for (const auto& member : module->Decls)
                {
                    const auto* header = std::get_if<clang::modulemap::HeaderDecl>(&member);
                    if (!header || header->Private || header->Umbrella || header->Excluded || header->Size || header->MTime)
                    {
                        llvm::errs() << path << ": only plain and textual header entries are supported\n";
                        return nullptr;
                    }
                    if (header->Textual)
                    {
                        continue;
                    }

                    llvm::SmallString<256> name;
                    if (!llvm::sys::path::is_absolute(header->Path))
                    {
                        name = llvm::sys::path::parent_path(path);
                    }
                    llvm::sys::path::append(name, header->Path);
                    llvm::sys::path::native(name);
                    llvm::sys::path::remove_dots(name, true);
                    if (!imports->addFile(name, 0, llvm::MemoryBuffer::getMemBufferCopy(contents, name)))
                    {
                        llvm::errs() << name << ": conflicting module mappings\n";
                        return nullptr;
                    }
                }
            }
        }

        auto base = llvm::vfs::createPhysicalFileSystem();
        auto overlay = llvm::makeIntrusiveRefCnt<llvm::vfs::OverlayFileSystem>(base.release());
        overlay->pushOverlay(imports);
        return overlay;
    }
}
