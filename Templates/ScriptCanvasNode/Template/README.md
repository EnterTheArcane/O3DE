## How to use this template

Use this template to produce a build target that may hold a library of Script Canvas nodes. 


This guide will assume that you have created a gem called `YourGem` using the command: 

```
<O3DE_PATH>\scripts\o3de create-gem -gn YourGem -gp <PATH\TO\YourGem>
```


## Instantiate the template
From your gems folder call this command:

```
<O3DE_PATH>\scripts\o3de create-from-template -tn ScriptCanvasNode -dp Code\Source\MyScriptCanvasNodes
```


## Steps after using this template

After running this template, there are still some manual steps needed in order to make it compile.

### Build with Forge

Add `ScriptCanvas` to the enclosing gem's dependencies in `gem.json`. In the enclosing gem's FORGE file, add this entry to the `dependencies.private` block of both the runtime and editor modules.

```pkl
"ScriptCanvasNodes/${Name}"
```

Forge discovers the nested recipe, generates the node from its XML using the ScriptCanvas gem's templates, and links its registration code directly into each module.

For monolithic builds, include the node header in the source file that declares the gem's runtime module. The header references the generated registration function so the launcher linker pulls it from the static module archive.

```cpp
#include <${Name}.h>
```

### Build with CMake

From the gems folder call the following command to add the newly created Script Canvas nodes folder to the Gems gem.json:

```
<O3DE_PATH>\scripts\o3de register -esgp . -es .\Code\Source\MyScriptCanvasNodes
```

Configure, generate, and build your project.
