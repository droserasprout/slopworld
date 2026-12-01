using System.Collections.Generic;
using System.Linq;

namespace SlopWorld.Tests
{
    static class CommandVariantTests
    {
        static CommandInfo App() =>
            new CommandInfo
            {
                Name = "agent",
                Description = "Agent",
                Cmd = "agent --embedded",
                Sandbox = new List<string> { "agent" },
                Variants = new List<CommandVariantInfo>
                {
                    new CommandVariantInfo { Name = "recommended", Args = "--quiet" },
                    new CommandVariantInfo
                    {
                        Name = "other",
                        Description = "Other",
                        Cmd = "other",
                    },
                },
            };

        public static void QualifiedNamesResolveVariantsOverTheirVanillaRoot()
        {
            var roots = new[] { App() };
            AssertEx.Equal("agent --embedded", CommandInfo.Find(roots, "agent").Cmd, "root");
            var recommended = CommandInfo.Find(roots, "agent/recommended");
            AssertEx.Equal("agent/recommended", recommended.Name, "qualified name");
            AssertEx.Equal("agent --embedded --quiet", recommended.Cmd, "args append");
            AssertEx.Equal("Agent", recommended.Description, "description inherits");
            AssertEx.Sequence(new[] { "agent" }, recommended.Sandbox, "sandbox inherits");
            AssertEx.Equal(0, recommended.Variants.Count, "resolved views have no variants");
            var other = CommandInfo.Find(roots, "agent/other");
            AssertEx.Equal("other", other.Cmd, "cmd replaces");
            AssertEx.Equal("Other", other.Description, "description overrides");
            AssertEx.True(CommandInfo.Find(roots, "agent/missing") == null, "missing variant");
            AssertEx.True(CommandInfo.Find(roots, "") == null, "empty name");
        }

        public static void AppNameStripsVariant()
        {
            AssertEx.Equal("codex", CommandInfo.AppName("codex/recommended"), "qualified");
            AssertEx.Equal("codex", CommandInfo.AppName("codex"), "bare");
            AssertEx.Equal("", CommandInfo.AppName(null), "missing");
        }

        public static void VariantsSurviveCopyAndWireRoundTripWithUnsetFields()
        {
            var original = App();
            var back = CommandInfo.FromWire(original.Copy().ToWire());
            AssertEx.Equal(2, back.Variants.Count, "variants survive");
            var recommended = back.Variants.Single(v => v.Name == "recommended");
            AssertEx.Equal("--quiet", recommended.Args, "args survive");
            AssertEx.True(recommended.Cmd == null, "unset cmd stays inherited");
            AssertEx.True(recommended.Description == null, "unset description stays inherited");
            var copy = original.Copy();
            copy.Variants[0].Args = "changed";
            AssertEx.Equal("--quiet", original.Variants[0].Args, "copies own their variants");
        }
    }
}
