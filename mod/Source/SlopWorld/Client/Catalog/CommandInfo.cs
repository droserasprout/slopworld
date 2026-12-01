using System.Collections.Generic;
using System.Linq;

namespace SlopWorld
{
    // A session command and its required sandbox presets.
    // Fetch current definitions so the dropdown can show command files added while the game runs.
    public class CommandInfo
    {
        public const string AgentKind = "agent";
        public const string ShellKind = "shell";

        public string Name = "";

        // Defaults use this role to keep agent CLIs and interactive shells in the right lists.
        public string Kind = AgentKind;
        public string Description = "";
        public string Source = "";

        // Base command before applying machine defaults and the agent's override.
        public string Cmd = "";
        public List<string> Sandbox = new List<string>();

        // Named launch overrides selected as `app/variant`. Resolved variants have none.
        public List<CommandVariantInfo> Variants = new List<CommandVariantInfo>();

        public const char VariantSeparator = '/';
        public const string RecommendedVariant = "recommended";

        // The app part of a possibly qualified command name, for app-specific behavior.
        public static string AppName(string name)
        {
            if (string.IsNullOrEmpty(name))
                return name ?? "";
            int separator = name.IndexOf(VariantSeparator);
            return separator < 0 ? name : name.Substring(0, separator);
        }

        public static string Qualified(string app, string variant) =>
            app + VariantSeparator + variant;

        // Matches the daemon: unset fields inherit; args append to the resulting command line.
        public CommandInfo Resolve(CommandVariantInfo variant)
        {
            string baseCmd = (variant.Cmd ?? Cmd).Trim();
            string args = (variant.Args ?? "").Trim();
            return new CommandInfo
            {
                Name = Qualified(Name, variant.Name),
                Kind = Kind,
                Description = variant.Description ?? Description,
                Source = Source,
                Cmd = args.Length == 0 ? baseCmd : baseCmd + " " + args,
                Sandbox = new List<string>(Sandbox),
            };
        }

        // Find a vanilla app or a flattened `app/variant` in a root catalog.
        public static CommandInfo Find(IEnumerable<CommandInfo> roots, string name)
        {
            if (string.IsNullOrEmpty(name))
                return null;
            int separator = name.IndexOf(VariantSeparator);
            if (separator < 0)
                return roots.FirstOrDefault(c => c.Name == name);
            string app = name.Substring(0, separator);
            string variantName = name.Substring(separator + 1);
            var root = roots.FirstOrDefault(c => c.Name == app);
            var variant = root?.Variants.FirstOrDefault(v => v.Name == variantName);
            return variant == null ? null : root.Resolve(variant);
        }

        public Wire.CommandPreset ToWire() =>
            new Wire.CommandPreset
            {
                Name = Name,
                Kind = Kind,
                Description = Description,
                Cmd = Cmd,
                Sandbox = { Sandbox },
                Variants = { Variants.Select(v => v.ToWire()) },
            };

        public CommandInfo Copy() =>
            new CommandInfo
            {
                Name = Name,
                Kind = Kind,
                Description = Description,
                Source = Source,
                Cmd = Cmd,
                Sandbox = new List<string>(Sandbox),
                Variants = Variants.Select(v => v.Copy()).ToList(),
            };

        public static CommandInfo FromWire(Wire.CommandPreset j) =>
            new CommandInfo
            {
                Name = j.Name,
                Kind = j.Kind,
                Description = j.Description,
                Source = j.Source,
                Cmd = j.Cmd,
                Sandbox = j.Sandbox.ToList(),
                Variants = j.Variants.Select(CommandVariantInfo.FromWire).ToList(),
            };
    }

    // A named override of its parent app. Null fields inherit from the parent.
    public class CommandVariantInfo
    {
        public string Name = "";
        public string Description;
        public string Cmd;
        public string Args;

        public CommandVariantInfo Copy() =>
            new CommandVariantInfo
            {
                Name = Name,
                Description = Description,
                Cmd = Cmd,
                Args = Args,
            };

        public Wire.CommandVariant ToWire()
        {
            var wire = new Wire.CommandVariant { Name = Name };
            if (Description != null)
                wire.Description = Description;
            if (Cmd != null)
                wire.Cmd = Cmd;
            if (Args != null)
                wire.Args = Args;
            return wire;
        }

        public static CommandVariantInfo FromWire(Wire.CommandVariant j) =>
            new CommandVariantInfo
            {
                Name = j.Name,
                Description = j.HasDescription ? j.Description : null,
                Cmd = j.HasCmd ? j.Cmd : null,
                Args = j.HasArgs ? j.Args : null,
            };
    }
}
