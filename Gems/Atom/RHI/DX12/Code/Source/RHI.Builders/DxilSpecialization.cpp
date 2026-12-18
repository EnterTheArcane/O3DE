/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include "DxilSpecialization.h"
#include <Atom/RHI.Edit/DxcCompiler.h>
#include <RHI/ShaderUtils.h>
#include <AzCore/PlatformIncl.h>
#include <AzCore/std/containers/array.h>

#include <dxc/DxilContainer/DxilContainer.h>
#include <llvm/Bitcode/BitstreamReader.h>
#include <llvm/Bitcode/LLVMBitCodes.h>
#include <llvm/Bitcode/ReaderWriter.h>
#include <llvm/IR/Constants.h>
#include <llvm/IR/GlobalVariable.h>
#include <llvm/IR/Instructions.h>
#include <llvm/IR/LLVMContext.h>
#include <llvm/IR/Module.h>
#include <llvm/Support/MemoryBuffer.h>
#include <llvm/Support/raw_ostream.h>
#include <bitset>

namespace AZ::DX12
{
    namespace
    {
        using Ids = std::bitset<SpecializationOptionCount>;
        using Offsets = ShaderStageFunction::SpecializationOffsets;
        constexpr unsigned RootBlock = ~0u;

        // The second call, with zero, prevents DXC from propagating a single argument through noinline.
        // Replace calls only to the exact identity function emitted by AZSLc.
        bool LowerOptions(llvm::Module& module, bool isLibrary, Ids& used)
        {
            llvm::Function* helper = module.getFunction("\1?__azsl_option@@YAHH@Z");
            if (!helper)
            {
                for (const llvm::Function& function : module)
                {
                    if (function.getName().find("__azsl_option") != llvm::StringRef::npos)
                    {
                        return false;
                    }
                }
                return true;
            }
            if (helper->arg_size() != 1
                || !helper->getReturnType()->isIntegerTy(32))
            {
                return false;
            }
            if (helper->size() != 1)
            {
                return false;
            }
            const auto* ret = llvm::dyn_cast<llvm::ReturnInst>(helper->front().getTerminator());
            if (!ret
                || ret->getReturnValue() != &*helper->arg_begin())
            {
                return false;
            }

            AZStd::array<llvm::GlobalVariable*, SpecializationOptionCount> globals{};
            bool anchor = false;
            while (!helper->use_empty())
            {
                auto* call = llvm::dyn_cast<llvm::CallInst>(*helper->user_begin());
                if (!call
                    || call->getCalledFunction() != helper)
                {
                    return false;
                }
                auto* arg = llvm::dyn_cast<llvm::ConstantInt>(call->getArgOperand(0));
                if (!arg)
                {
                    return false;
                }
                // -Od keeps calls for unused global initializers. They have no operand to patch.
                if (call->use_empty())
                {
                    call->eraseFromParent();
                    continue;
                }
                llvm::Value* replacement = arg;
                const uint64_t value = arg->getZExtValue();
                if (!value)
                {
                    anchor = true;
                }
                else if (value <= used.size())
                {
                    const size_t id = value - 1;
                    auto* marker = llvm::ConstantInt::get(llvm::Type::getInt32Ty(module.getContext()), SCSentinelValue + id);
                    if (!used.test(id) && !marker->use_empty())
                    {
                        return false;
                    }
                    replacement = marker;
                    if (isLibrary)
                    {
                        // LLVM writes function-local constants once per export. Share one patch location across all exports.
                        if (!globals[id])
                        {
                            globals[id] = new llvm::GlobalVariable(
                                module, marker->getType(), true, llvm::GlobalValue::InternalLinkage, marker);
                        }
                        replacement = new llvm::LoadInst(globals[id], "", call);
                    }
                    used.set(id);
                }
                else
                {
                    return false;
                }
                call->replaceAllUsesWith(replacement);
                call->eraseFromParent();
            }
            // The library's RDAT function table still describes the helper, even after its calls have been lowered.
            if (!isLibrary)
            {
                helper->eraseFromParent();
            }
            return anchor || used.none();
        }

        // A literal record code consumes no bits, so the VBR8 operand starts at the record's first bit.
        bool HasSingleVbr8Operand(const llvm::BitCodeAbbrev& format)
        {
            if (format.getNumOperandInfos() != 2
                || !format.getOperandInfo(0).isLiteral())
            {
                return false;
            }
            const llvm::BitCodeAbbrevOp& operand = format.getOperandInfo(1);
            if (operand.isLiteral()
                || operand.getEncoding() != llvm::BitCodeAbbrevOp::VBR)
            {
                return false;
            }
            return operand.getEncodingData() == 8;
        }

        bool ReadConstant(
            llvm::BitstreamCursor& cursor,
            unsigned abbreviation,
            uint64_t base,
            Ids& remaining,
            Offsets& offsets)
        {
            using namespace llvm;
            const uint64_t start = cursor.GetCurrentBitNo();
            SmallVector<uint64_t, 4> values;
            if (cursor.readRecord(abbreviation, values) != bitc::CST_CODE_INTEGER)
            {
                return true;
            }
            // Markers are positive integers. DXC stores the sign in the low bit.
            if (values.size() != 1
                || (values[0] & 1))
            {
                return true;
            }
            const uint64_t value = values[0] >> 1;
            if ((value & SCSentinelMask) != SCSentinelValue)
            {
                return true;
            }
            const uint32_t id = static_cast<uint32_t>(value - SCSentinelValue);
            if (!remaining.test(id)
                || start + base > UINT32_MAX)
            {
                return false;
            }
            if (abbreviation < bitc::FIRST_APPLICATION_ABBREV
                || !HasSingleVbr8Operand(*cursor.getAbbrev(abbreviation)))
            {
                return false;
            }
            if (cursor.GetCurrentBitNo() - start != SpecializationEncodedBits)
            {
                return false;
            }
            remaining.reset(id);
            offsets.emplace(id, static_cast<uint32_t>(base + start));
            return true;
        }

        bool ReadBlock(
            llvm::BitstreamCursor& cursor,
            unsigned block,
            uint64_t base,
            Ids& remaining,
            Offsets& offsets)
        {
            using namespace llvm;
            while (!cursor.AtEndOfStream())
            {
                const BitstreamEntry entry = cursor.advance();
                if (entry.Kind == BitstreamEntry::EndBlock)
                {
                    return true;
                }
                if (entry.Kind == BitstreamEntry::SubBlock)
                {
                    if (entry.ID == bitc::BLOCKINFO_BLOCK_ID)
                    {
                        if (cursor.ReadBlockInfoBlock())
                        {
                            return false;
                        }
                    }
                    else if (entry.ID == bitc::MODULE_BLOCK_ID
                        || entry.ID == bitc::FUNCTION_BLOCK_ID
                        || entry.ID == bitc::CONSTANTS_BLOCK_ID)
                    {
                        if (cursor.EnterSubBlock(entry.ID))
                        {
                            return false;
                        }
                        if (!ReadBlock(cursor, entry.ID, base, remaining, offsets))
                        {
                            return false;
                        }
                    }
                    else if (cursor.SkipBlock())
                    {
                        return false;
                    }
                    continue;
                }
                if (entry.Kind != BitstreamEntry::Record)
                {
                    return false;
                }
                if (block != bitc::CONSTANTS_BLOCK_ID)
                {
                    cursor.skipRecord(entry.ID);
                    continue;
                }
                if (!ReadConstant(cursor, entry.ID, base, remaining, offsets))
                {
                    return false;
                }
            }
            return block == RootBlock;
        }
    }

    bool PrepareSpecialization(RHI::ShaderPlatformInterface::StageDescriptor::ByteCode& bytes, Offsets& offsets)
    {
        using namespace hlsl;
        offsets.clear();
        auto* header = IsDxilContainerLike(bytes.data(), bytes.size());
        if (!header
            || !IsValidDxilContainer(header, bytes.size())
            || header->ContainerSizeInBytes != bytes.size())
        {
            return false;
        }
        const auto* part = GetDxilPartByType(header, DFCC_DXIL);
        if (!part || GetDxilContainerPart(header, header->PartCount - 1) != part)
        {
            return false;
        }
        const auto* program = reinterpret_cast<const DxilProgramHeader*>(GetDxilPartData(part));
        if (!IsValidDxilProgramHeader(program, part->PartSize)
            || program->SizeInUint32 * sizeof(uint32_t) != part->PartSize
            || program->BitcodeHeader.BitcodeOffset < sizeof(DxilBitcodeHeader))
        {
            return false;
        }
        const char* data = nullptr;
        uint32_t length = 0;
        GetDxilProgramBitcode(program, &data, &length);
        llvm::LLVMContext context;
        auto parsed = llvm::parseBitcodeFile(llvm::MemoryBufferRef(llvm::StringRef(data, length), "shader"), context);
        Ids remaining;
        const bool isLibrary = GetVersionShaderType(program->ProgramVersion) == DXIL::ShaderKind::Library;
        if (!parsed || !LowerOptions(**parsed, isLibrary, remaining))
        {
            AZ_Error("DXIL", false, "Could not read the DXIL module or lower the AZSLc specialization helper");
            return false;
        }
        if (remaining.none())
        {
            return true;
        }
        llvm::SmallVector<char, 0> binary;
        llvm::raw_svector_ostream output(binary);
        llvm::WriteBitcodeToFile(parsed->get(), output);
        output.flush();
        const auto* start = reinterpret_cast<const unsigned char*>(binary.data());
        llvm::BitstreamReader reader(start, start + binary.size());
        llvm::BitstreamCursor cursor(reader);
        if (!llvm::isRawBitcode(start, start + binary.size()))
        {
            return false;
        }
        cursor.JumpToBit(32); // Skip the raw LLVM bitcode signature checked above.
        const size_t prefix = reinterpret_cast<const uint8_t*>(program) - bytes.data();
        const size_t bitcodeOffset = prefix + sizeof(DxilProgramHeader);
        Offsets positions;
        if (binary.size() % 4
            || bitcodeOffset + binary.size() > DxilContainerMaxSize)
        {
            AZ_Error("DXIL", false, "Invalid size for the rewritten DXIL program");
            return false;
        }
        if (!ReadBlock(cursor, RootBlock, bitcodeOffset * 8, remaining, positions)
            || remaining.any())
        {
            AZ_Error("DXIL", false, "Expected one distinct VBR8 operand for each live specialization constant");
            return false;
        }
        // Retain reflection, debug identity, root signature, signatures and pipeline state validation.
        // Only the final DXIL program changes. Reacquire pointers after resizing.
        const uint32_t version = program->ProgramVersion;
        const uint32_t dxilVersion = program->BitcodeHeader.DxilVersion;
        bytes.resize(bitcodeOffset + binary.size());
        header = reinterpret_cast<DxilContainerHeader*>(bytes.data());
        header->ContainerSizeInBytes = static_cast<uint32_t>(bytes.size());
        header->Hash = {};
        auto* updated = GetDxilContainerPart(header, header->PartCount - 1);
        updated->PartSize = static_cast<uint32_t>(sizeof(DxilProgramHeader) + binary.size());
        InitProgramHeader(*reinterpret_cast<DxilProgramHeader*>(GetDxilPartData(updated)), version, dxilVersion, static_cast<uint32_t>(binary.size()));
        memcpy(bytes.data() + bitcodeOffset, binary.data(), binary.size());
        if (!IsValidDxilContainer(header, bytes.size())
            || !RHI::ValidateDxilWithDxc(bytes))
        {
            return false;
        }
        offsets = AZStd::move(positions);
        return true;
    }
}
