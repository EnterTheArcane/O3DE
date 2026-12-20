/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <llvm/ADT/DenseMap.h>
#include <llvm/ADT/DenseSet.h>
#include <llvm/ADT/StringExtras.h>
#include <llvm/Bitcode/BitcodeReader.h>
#include <llvm/Bitcode/BitcodeWriter.h>
#include <llvm/IR/DebugInfo.h>
#include <llvm/IR/GlobalAlias.h>
#include <llvm/IR/IRBuilder.h>
#include <llvm/IR/InstIterator.h>
#include <llvm/IR/IntrinsicInst.h>
#include <llvm/IR/ReplaceConstant.h>
#include <llvm/IR/Verifier.h>
#include <llvm/Support/FileSystem.h>
#include <llvm/Support/MemoryBuffer.h>
#include <llvm/Support/SHA256.h>
#include <llvm/Support/ToolOutputFile.h>
#include <llvm/Transforms/Utils/Cloning.h>
#include <llvm/Transforms/Utils/ModuleUtils.h>

namespace
{
    using namespace llvm;

    struct Symbols
    {
        SmallVector<Constant*> m_bindings;
        SmallVector<Function*> m_bodies;
        SmallVector<GlobalValue*> m_residentOnly;
    };

    DenseSet<const Function*> FindInitializers(Module& module)
    {
        DenseSet<const Function*> initializers;
        SmallVector<const Function*> pending;
        for (StringRef name : { "llvm.global_ctors", "llvm.global_dtors" })
        {
            const auto* list = module.getGlobalVariable(name);
            if (!list || !list->hasInitializer())
            {
                continue;
            }
            for (const Value* element : list->getInitializer()->operands())
            {
                const auto* entry = dyn_cast<ConstantStruct>(element);
                if (entry && entry->getNumOperands() >= 2)
                {
                    if (const auto* function = dyn_cast<Function>(entry->getOperand(1)->stripPointerCastsAndAliases()))
                    {
                        pending.push_back(function);
                    }
                }
            }
        }

        while (!pending.empty())
        {
            const Function* function = pending.pop_back_val();
            if (function->isDeclaration() || !initializers.insert(function).second)
            {
                continue;
            }
            for (const Instruction& instruction : instructions(function))
            {
                if (const auto* call = dyn_cast<CallBase>(&instruction))
                {
                    if (const auto* callee = dyn_cast<Function>(call->getCalledOperand()->stripPointerCastsAndAliases()))
                    {
                        pending.push_back(callee);
                    }
                }
            }
        }
        return initializers;
    }

    bool CanRedirect(const Function& function)
    {
        const auto* debug = function.getSubprogram();
        if ((!debug || !debug->getType()) &&
            (function.getReturnType()->isPointerTy() ||
             llvm::any_of(
                 function.args(),
                 [](const Argument& argument)
                 {
                     return argument.getType()->isPointerTy();
                 })))
        {
            return false;
        }
        return function.isStrongDefinitionForLinker() && function.doesNotThrow() && !function.isVarArg() && !function.hasPersonalityFn() &&
            !function.hasFnAttribute(Attribute::Naked) && !function.hasFnAttribute(Attribute::NoReturn) &&
            !function.hasFnAttribute(Attribute::ReturnsTwice) && !function.hasFnAttribute(Attribute::AlwaysInline);
    }

    Error CollectSymbols(Module& module, Symbols& symbols)
    {
        const auto units = module.debug_compile_units();
        if (units.empty() ||
            llvm::any_of(
                units,
                [](const DICompileUnit* unit)
                {
                    return unit->getEmissionKind() != DICompileUnit::FullDebug;
                }))
        {
            return createStringError("full debug information required for layout comparison");
        }
        if (module.getDataLayout().getPointerSize() != 8 || !module.ifunc_empty())
        {
            return createStringError("unsupported address model or indirect function");
        }
        for (GlobalAlias& alias : module.aliases())
        {
            // MS ABI virtual tables point past an RTTI descriptor. Deleting destructors can alias the same function.
            const auto* function = dyn_cast<Function>(alias.getAliasee());
            const bool directFunction = function && alias.getValueType() == function->getFunctionType();
            if ((!directFunction && !isa_and_nonnull<GlobalVariable>(alias.getAliaseeObject())) || alias.isThreadLocal())
            {
                return createStringError("unsupported alias: " + alias.getName());
            }
            symbols.m_bindings.push_back(&alias);
            symbols.m_residentOnly.push_back(&alias);
        }
        for (GlobalVariable& data : module.globals())
        {
            symbols.m_residentOnly.push_back(&data);
            StringRef name = data.getName();
            if (name == "llvm.global_ctors" || name == "llvm.global_dtors" || name == "llvm.used" || name == "llvm.compiler.used")
            {
                continue;
            }
            if (name.starts_with("llvm."))
            {
                return createStringError("unsupported storage: " + data.getName());
            }
            symbols.m_bindings.push_back(&data);
        }
        for (Function& function : module)
        {
            if (function.isIntrinsic())
            {
                continue;
            }
            symbols.m_bindings.push_back(&function);
        }
        auto byName = [](const Value* left, const Value* right)
        {
            return left->getName() < right->getName();
        };
        llvm::stable_sort(symbols.m_bindings, byName);
        const auto initializers = FindInitializers(module);
        for (Constant* binding : symbols.m_bindings)
        {
            if (auto* function = dyn_cast<Function>(binding))
            {
                if (CanRedirect(*function) && !initializers.contains(function))
                {
                    symbols.m_bodies.push_back(function);
                }
                else
                {
                    symbols.m_residentOnly.push_back(function);
                }
            }
        }
        if (symbols.m_bodies.empty())
        {
            return createStringError("translation unit has no redirectable function bodies");
        }
        return Error::success();
    }

    // Opaque IR pointers lose the types used by existing callers, including callback arguments.
    void WriteType(raw_ostream& stream, const DIType* type)
    {
        if (!type)
        {
            stream << "()";
            return;
        }
        stream << '(' << type->getTag() << ' ' << type->getName() << ' ' << type->getSizeInBits();
        if (const auto* derived = dyn_cast<DIDerivedType>(type))
        {
            WriteType(stream, derived->getBaseType());
        }
        else if (const auto* signature = dyn_cast<DISubroutineType>(type))
        {
            stream << ' ' << static_cast<unsigned>(signature->getCC());
            for (const DIType* parameter : signature->getTypeArray())
            {
                WriteType(stream, parameter);
            }
        }
        else if (const auto* composite = dyn_cast<DICompositeType>(type))
        {
            stream << ' ' << composite->getIdentifier();
            WriteType(stream, composite->getBaseType());
        }
        stream << ')';
    }

    std::string GetSignature(Module& module, StringRef name, const Symbols& symbols)
    {
        std::string description;
        raw_string_ostream stream(description);
        stream << "O3DEHotReload/5\n" << name << '\n';
        for (const auto* symbol : symbols.m_bindings)
        {
            stream << symbol->getName() << '\n';
        }

        // Retain the complete IR of every definition that must stay resident. Only redirectable bodies may differ.
        DenseSet<const GlobalValue*> replaceable;
        for (const Function* body : symbols.m_bodies)
        {
            stream << body->getName() << ' ' << body->getLinkage();
            if (const auto* debug = body->getSubprogram())
            {
                WriteType(stream, debug->getType());
            }
            stream << '\n';
            replaceable.insert(body);
        }
        ValueToValueMapTy mapping;
        auto fixed = CloneModule(
            module,
            mapping,
            [&](const GlobalValue* value)
            {
                return !replaceable.contains(value);
            });
        StripDebugInfo(*fixed);
        fixed->setModuleIdentifier("");
        fixed->print(stream, nullptr);

        DebugInfoFinder debug;
        debug.processModule(module);
        for (const DIType* type : debug.types())
        {
            const auto* record = dyn_cast<DICompositeType>(type);
            if (!record || record->isForwardDecl())
            {
                continue;
            }
            stream << record->getIdentifier() << ' ' << record->getName() << ' ' << record->getSizeInBits() << '\n';
            for (const DINode* element : record->getElements())
            {
                if (const auto* member = dyn_cast<DIDerivedType>(element))
                {
                    stream << member->getTag() << ' ' << member->getName() << ' ' << member->getOffsetInBits() << ' '
                           << member->getSizeInBits();
                    WriteType(stream, member->getBaseType());
                    stream << '\n';
                }
            }
        }
        return toHex(SHA256::hash(arrayRefFromStringRef(description)));
    }

    void MakePrivate(Function& body)
    {
        body.setComdat(nullptr);
        body.setDLLStorageClass(GlobalValue::DefaultStorageClass);
        body.setVisibility(GlobalValue::DefaultVisibility);
        body.setLinkage(GlobalValue::InternalLinkage);
    }

    void CreateEntries(Module& module, GlobalVariable* unit, Symbols& symbols)
    {
        IRBuilder<> builder(module.getContext());
        auto* pointer = builder.getPtrTy();
        auto enter = module.getOrInsertFunction("O3DEHotReloadEnter", pointer, pointer, builder.getInt64Ty());
        auto leave = module.getOrInsertFunction("O3DEHotReloadLeave", builder.getVoidTy());

        size_t index = 0;
        for (Constant*& binding : symbols.m_bindings)
        {
            if (auto* data = dyn_cast<GlobalVariable>(binding); data && (data->isThreadLocal() || data->hasDLLImportStorageClass()))
            {
                auto* resolver = Function::Create(FunctionType::get(pointer, false), GlobalValue::InternalLinkage, "", &module);
                builder.SetInsertPoint(BasicBlock::Create(module.getContext(), "entry", resolver));
                // Imported data lives behind the DLL import table. Its address cannot be a static initializer.
                Value* address = data;
                if (data->isThreadLocal())
                {
                    address = builder.CreateThreadLocalAddress(data);
                }
                builder.CreateRet(address);
                binding = resolver;
                continue;
            }
            auto* body = dyn_cast<Function>(binding);
            if (index == symbols.m_bodies.size() || symbols.m_bodies[index] != body)
            {
                continue;
            }
            auto* entry = Function::Create(body->getFunctionType(), body->getLinkage(), "", &module);
            entry->copyAttributesFrom(body);
            entry->takeName(body);
            entry->setComdat(body->getComdat());
            entry->removeFnAttr(Attribute::AlwaysInline);
            entry->addFnAttr(Attribute::NoInline);
            body->replaceAllUsesWith(entry);
            binding = entry;
            MakePrivate(*body);

            builder.SetInsertPoint(BasicBlock::Create(module.getContext(), "entry", entry));
            Value* target = builder.CreateCall(enter, { unit, builder.getInt64(index++) });
            SmallVector<Value*> arguments;
            for (Argument& argument : entry->args())
            {
                arguments.push_back(&argument);
            }
            auto* call = builder.CreateCall(entry->getFunctionType(), target, arguments);
            call->setCallingConv(entry->getCallingConv());
            call->setAttributes(entry->getAttributes());
            builder.CreateCall(leave);
            if (entry->getReturnType()->isVoidTy())
            {
                builder.CreateRetVoid();
            }
            else
            {
                builder.CreateRet(call);
            }
        }
    }

    Error ImportBindings(GlobalVariable* unit, const Symbols& symbols)
    {
        DenseMap<Value*, size_t> indices;
        for (auto [index, binding] : enumerate(symbols.m_bindings))
        {
            indices[binding] = index;
        }

        // Constants can embed addresses inside a field access. Expose those references before changing the storage owner.
        convertUsersOfConstantsToInstructions(symbols.m_bindings);
        for (Function* body : symbols.m_bodies)
        {
            MakePrivate(*body);
            IRBuilder<> builder(&*body->getEntryBlock().getFirstInsertionPt());
            auto* pointer = builder.getPtrTy();
            auto* slot = builder.CreateStructGEP(unit->getValueType(), unit, 1);
            auto* bindings = builder.CreateLoad(pointer, slot);
            DenseMap<Value*, Value*> imports;
            for (Instruction& instruction : make_early_inc_range(instructions(body)))
            {
                auto* intrinsic = dyn_cast<IntrinsicInst>(&instruction);
                const bool tlsAddress = intrinsic && intrinsic->getIntrinsicID() == Intrinsic::threadlocal_address;
                for (Use& operand : instruction.operands())
                {
                    auto index = indices.find(operand.get());
                    if (index == indices.end())
                    {
                        continue;
                    }
                    Value*& imported = imports[operand.get()];
                    if (!imported)
                    {
                        auto* address = builder.CreateInBoundsGEP(pointer, bindings, builder.getInt64(index->second));
                        imported = builder.CreateLoad(pointer, address);
                        if (auto* data = dyn_cast<GlobalVariable>(operand.get());
                            data && data->hasDLLImportStorageClass() && !data->isThreadLocal())
                        {
                            imported = builder.CreateCall(FunctionType::get(pointer, false), imported);
                        }
                    }
                    if (auto* data = dyn_cast<GlobalVariable>(operand.get()); data && data->isThreadLocal())
                    {
                        if (isa<PHINode>(instruction))
                        {
                            return createStringError("unsupported TLS address on an incoming edge: " + data->getName());
                        }
                        IRBuilder<> atUse(&instruction);
                        auto* address = atUse.CreateCall(FunctionType::get(pointer, false), imported);
                        if (tlsAddress)
                        {
                            instruction.replaceAllUsesWith(address);
                            instruction.eraseFromParent();
                            break;
                        }
                        // Clang emits a direct TLS load for the MS runtime's local-static initialization epoch.
                        operand.set(address);
                        continue;
                    }
                    operand.set(imported);
                }
            }
        }

        for (GlobalValue* data : symbols.m_residentOnly)
        {
            if (auto* function = dyn_cast<Function>(data))
            {
                function->dropAllReferences();
            }
            else
            {
                data->dropAllReferences();
            }
        }
        for (GlobalValue* data : symbols.m_residentOnly)
        {
            data->removeDeadConstantUsers();
            if (!data->use_empty())
            {
                return createStringError("unresolved resident reference: " + data->getName());
            }
            data->eraseFromParent();
        }
        return Error::success();
    }

    Constant* CreateTable(Module& module, ArrayRef<Constant*> values)
    {
        auto* type = ArrayType::get(PointerType::getUnqual(module.getContext()), values.size());
        return new GlobalVariable(module, type, true, GlobalValue::PrivateLinkage, ConstantArray::get(type, values));
    }

    void RegisterResident(Module& module, StringRef name, GlobalVariable* unit)
    {
        IRBuilder<> builder(module.getContext());
        auto* pointer = builder.getPtrTy();
        auto* type = FunctionType::get(builder.getVoidTy(), false);
        auto* load = Function::Create(type, GlobalValue::InternalLinkage, "HotReloadLoad", &module);
        auto* unload = Function::Create(type, GlobalValue::InternalLinkage, "HotReloadUnload", &module);
        builder.SetInsertPoint(BasicBlock::Create(module.getContext(), "entry", unload));
        auto remove = module.getOrInsertFunction("O3DEHotReloadUnregister", builder.getVoidTy(), pointer);
        builder.CreateCall(remove, { unit });
        builder.CreateRetVoid();

        builder.SetInsertPoint(BasicBlock::Create(module.getContext(), "entry", load));
        Value* registration = unit;
        if (module.getTargetTriple().isOSWindows())
        {
            // With /MD, DLL detach runs the module's atexit table but skips the global destructor section.
            auto atExit = module.getOrInsertFunction("atexit", builder.getInt32Ty(), pointer);
            auto* status = builder.CreateCall(atExit, { unload });
            // A failed cleanup registration must block publication without retaining a pointer into the DLL.
            registration = builder.CreateSelect(builder.CreateICmpEQ(status, builder.getInt32(0)), unit, ConstantPointerNull::get(pointer));
        }
        else
        {
            appendToGlobalDtors(module, unload, 65535);
        }
        auto add = module.getOrInsertFunction("O3DEHotReloadRegister", builder.getVoidTy(), pointer, pointer);
        builder.CreateCall(add, { builder.CreateGlobalString(name, "HotReloadName", 0, &module), registration });
        builder.CreateRetVoid();
        appendToGlobalCtors(module, load, 65535);
    }

    Error Prepare(Module& module, StringRef name, StringRef mode)
    {
        const bool resident = mode != "candidate";
        Symbols symbols;
        if (Error error = CollectSymbols(module, symbols))
        {
            return error;
        }
        const auto signature = GetSignature(module, name, symbols);
        IRBuilder<> builder(module.getContext());
        auto* pointer = builder.getPtrTy();
        auto* type = StructType::get(pointer, pointer, pointer);
        auto* unit = new GlobalVariable(module, type, false, GlobalValue::InternalLinkage, nullptr, "HotReloadUnit");

        Constant* bindings = ConstantPointerNull::get(pointer);
        if (resident)
        {
            CreateEntries(module, unit, symbols);
            bindings = CreateTable(module, symbols.m_bindings);
        }
        else if (Error error = ImportBindings(unit, symbols))
        {
            return error;
        }
        SmallVector<Constant*> functions(symbols.m_bodies.begin(), symbols.m_bodies.end());
        auto* key = builder.CreateGlobalString(signature, "HotReloadSignature", 0, &module);
        unit->setInitializer(ConstantStruct::get(type, { key, bindings, CreateTable(module, functions) }));
        if (mode == "register")
        {
            RegisterResident(module, name, unit);
        }

        auto* getter = Function::Create(FunctionType::get(pointer, false), GlobalValue::ExternalLinkage, "O3DEHotReload" + name, &module);
        if (!resident && module.getTargetTriple().isOSWindows())
        {
            getter->setDLLStorageClass(GlobalValue::DLLExportStorageClass);
        }
        builder.SetInsertPoint(BasicBlock::Create(module.getContext(), "entry", getter));
        builder.CreateRet(unit);
        if (verifyModule(module, &errs()))
        {
            return createStringError("invalid prepared module");
        }
        return Error::success();
    }

    Error Run(StringRef mode, StringRef name, StringRef input, StringRef output)
    {
        LLVMContext context;
        auto buffer = MemoryBuffer::getFile(input);
        if (!buffer)
        {
            return errorCodeToError(buffer.getError());
        }
        auto module = parseBitcodeFile((*buffer)->getMemBufferRef(), context);
        if (!module)
        {
            return module.takeError();
        }
        if (Error error = Prepare(**module, name, mode))
        {
            return error;
        }
        std::error_code code;
        ToolOutputFile file(output, code, sys::fs::OF_None);
        if (code)
        {
            return errorCodeToError(code);
        }
        WriteBitcodeToFile(**module, file.os());
        file.os().close();
        if (file.os().has_error())
        {
            return errorCodeToError(file.os().error());
        }
        file.keep();
        return Error::success();
    }
} // namespace

int main(int argc, char** argv)
{
    if (argc != 5 ||
        (llvm::StringRef(argv[1]) != "resident" && llvm::StringRef(argv[1]) != "candidate" && llvm::StringRef(argv[1]) != "register"))
    {
        llvm::errs() << "Usage: HotReloadPrepare resident|register|candidate <unit> <input.bc> <output.bc>\n";
        return 1;
    }
    if (auto error = Run(argv[1], argv[2], argv[3], argv[4]))
    {
        llvm::logAllUnhandledErrors(std::move(error), llvm::errs(), "HotReloadPrepare: ");
        return 1;
    }
    return 0;
}
