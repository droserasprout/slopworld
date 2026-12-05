# Game-free C# tests

Run `just mod-test`. Build and coverage commands belong
to [Build from source](../docs/src/development/build.md).

The mod does not build, and CI does not run these tests.

`just mod-coverage` enforces at least 92.38% total line coverage. The gate measures
linked production sources in the game-free harness, not the entire mod; test files are
excluded.

The .NET 10/CoreCLR project explicitly links production sources and supplies substitutes
for game/Unity dependencies. NUnitLite uses a non-parallel fixture; the harness finds
test types whose names end in `Tests` and invokes qualifying public static methods.
Tests cover the game layer's pure policies and the sprite-sequence reference. Individual
tests own the detailed behavior inventory.

The Harmony runtime fixture patches and restores a managed method using the shipped
DLL. Substitutes do not verify game target binding or native drawing/input. Test output,
including `TestResult.xml`, belongs in the executable output directory, not the
shipped `Assemblies/` tree. RimWorld must not load test/substitute assemblies.
Game checks, when requested, use [build diagnostics](../docs/src/development/build.md).

Run coverage and binding checks sequentially. Both rebuild the same test output
with different debug settings; concurrent builds can overwrite the instrumented
assembly and produce empty coverage.

`just mod-check-build` also runs `GameBindings` against the installed game and built mod
in an isolated assembly context. It resolves native text targets and field geometry,
and applies the swapchain rewrite to the game's actual IL. It does not start the game
or validate rendering. Keep this check separate from the game-free coverage denominator.
It also checks the native window-close request and keyboard-dispatch rewrite against installed
IL, including preservation of the native text-edit shortcut path.
Camera edge-scroll checks verify that both fullscreen rewrites replace only the
display getter, preserving the game's remaining scrolling logic.

Harmony comes from the .NET 10 asset of the pinned Lib.Harmony package.
The runtime smoke test must exercise patching and unpatching. Test-harness CLR
support does not establish game-target bindings or native rendering behavior.
