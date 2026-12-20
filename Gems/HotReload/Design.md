# Native hot reload in O3DE

The release goal covers source-built engine, Editor, Gem and project code, including core systems. Reload has to preserve a working session when the engine cannot establish compatibility. A successful compile is only the first check. [The test guide](README.md) records what runs today.

## Decisions and evidence

* Keep a stable callable address in the original image. Prepare before optimization to prevent a local call or a cached virtual function from silently keeping the old implementation. Preserve the resident storage, its initialization guards and thread-local address lookup. The Camera and logger tests exercise these differences directly.
* Start with the platform loader. Native debug information, loader notifications and platform unwind metadata are useful even before a debugger integration exists. On Windows, ORC with RuntimeDyld passed the two object-linking tests. The JITLink comparison failed on COFF unwind relocations. Keep the latter as a reproducible experiment. The current Apple silicon path uses native dynamic libraries and does not require a writable executable heap.
* Give each generation its own image and debug output. Never overwrite an image the debugger may have loaded. The supported handoff is one local worker and one application per private session, with one publisher on the system tick. The worker cannot decide that activation succeeded.
* Keep platform-specific image handling behind [the loader contract](Code/Source/Runtime/Loader.h). A restricted overlay supplies `Code/Platform/<platform>/Loader.cpp` through the Gem PAL directory. A loader must resolve only the requested image's own exports and retain its mapping while any address can escape. A platform also needs an approved build, signing and delivery path. No restricted platform has been validated.
* Use a shared registry across modules. The loader can invoke module initializers or finalizers, so release the registry mutex while opening and resolving a generation. Verify the complete expected name set and reject a changed registry revision before dereferencing resident records. Unregister while the resident's code and data are still mapped. The Windows DLL test caught a registration that survived unload when cleanup used only the LLVM global destructor list.

## Publication contract

1. Capture the original build identity and inputs. Queue changes while work runs. Do not write into the running build's object directory when preparing a candidate.
2. Compile and link in a new directory. A complete result lists every unit. A failure carries a diagnostic and identifies the detailed build log. The host only considers the current ticket.
3. Validate the entire resident and candidate set. Match entries, data bindings, reachable type shapes and retained definitions. Refuse missing evidence. A new header, changed build dependency or incompatible type currently ends this attempt.
4. Reach quiescence without blocking the main thread on outstanding work. Publish every entry in one critical section. Readers may see either complete generation. Reject, defer or time out without changing any resident entries if validation or quiescence fails.
5. Keep previous images resident until callbacks, queued work and debugger references have a proven retirement boundary. Current successful images stay resident for the process lifetime. A crash in arbitrary newly executed C++ cannot be rolled back by the dispatch gate.

## Implementation and qualification gates

| Stage | Exit evidence required |
| --- | --- |
| A. Native mechanics | Exercise direct and saved calls, virtual dispatch, data and TLS, lifetime, ABI rejection, repeated publication and loader failure in Debug and optimized builds. Compare native loading with LLVM linkers using the same objects. |
| B. Real engine builds | Keep the Camera and AzCore tests. Add an Editor action and Atom component exercising actual render and job threads. Capture generated files, compiler identity, flags and all header consumers, including static libraries linked into several modules. Check full and incremental builds against the same target graph. |
| C. Safe activation | Introduce a host rendezvous outside replaceable call frames. Drain or fence participating job, render, script and event queues. Require an ownership record for asynchronous callbacks. Test persistent main loops, worker starvation, module unload and exceptions before enabling preparation for the whole engine. |
| D. Live state | Build candidate objects in isolated reflection contexts. Capture the old state, compute a lossless migration, validate every reference, and switch code, identities and reflection together. Preserve component and entity IDs, activation state, services, selections, undo and prefab overrides. Inject failures after each preparation step. |
| E. Developer workflow | Exercise the command, shortcut, IDE request and optional save path in the running Editor and launcher. Surface the blocker and build log. Provide a user-initiated rebuild and restart through the normal save and shutdown path. Verify source breakpoints and stacks across generations. |
| F. Platform support | Run native Windows x64, Linux x64 and ARM64, and macOS ARM64 on 15 and 26. Record OS, SDK, compiler, architecture and debugger separately. Test signed development builds. Prove the overlay contract with a private provider independently of the host worker. |
| G. Release criteria | Measure edit-to-observed-change, foreground pause, idle overhead, generation memory, clean and incremental build time and prepared call cost. Stress long sessions and cancellation. Compare shipping binaries, imports, symbol lists and packaged artifacts with a clean control. |

### State and pointer safety

The scalar planner owns its before and after snapshots. It accepts an unambiguous identity and exact value conversion. A name-only schema cannot infer that an arbitrary deletion and addition represent a rename. Compiler metadata or a stable identifier must supply that evidence. The current AzCore adapter captures serialized names for flat scalar fields. It does not replace the Editor's live contexts.

In a development build, generate visitors for known owners and object members and register allocation, construction and destruction separately. Represent each destination as an object identity plus a stable subobject path. Under quiescence, validate lifetimes, aliases and the current value of each external slot before applying any writes. The explicit slot tests require independent coverage information. They do not prove automatic discovery. Rebuild owners of non-rebindable references and pointer-keyed containers. Invalidate only caches with a defined repopulation path. Refuse unknown stack roots, opaque retention and ambiguous ownership.

Keep candidate construction and validation isolated. A future activation transaction must reserve resources and precompute repairs before entering its no-fail commit section. It must keep the old descriptors, object graph and registry alive until new activation has succeeded. Retire objects using the implementation that constructed them. If activation has irreversible side effects, require a restart until the subsystem supplies a reversible handoff.

### When a gate fails

Reduce a failure to a test that reproduces it on the previous implementation. Determine whether the missing evidence belongs in compiler metadata, the build graph, a platform loader, a subsystem lifetime contract or an Editor adapter. Compare alternatives against the same rejected edit, including its diagnostics and the subsequent successful reload. Record the measured outcome, new limits and remaining platform tests here and in the test guide before expanding support. Avoid declaring a platform supported on the strength of a deployment target or emulator run.
