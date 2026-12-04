using System;
using System.Collections.Generic;
using Verse;

namespace SlopWorld
{
    public static partial class Patch_LoadingTips
    {
        // Some tips end with a ` (` marker; Strip removes it before display.
        const string Sad = " (";

        static readonly LoadingTipSelection StreamSelection = new LoadingTipSelection();

        static string NextStreamTip(int columns, int occupied)
        {
            var pool = new List<string>();
            foreach (string tip in Tips)
                pool.Add(Strip(tip));
            return StreamSelection.Pick(pool, columns, occupied, Dice);
        }

        static string Strip(string tip)
        {
            if (tip.EndsWith(Sad, StringComparison.Ordinal))
                return tip.Substring(0, tip.Length - Sad.Length);
            return tip;
        }

        static readonly List<string> Tips = LoadTips();

        static List<string> LoadTips()
        {
            using (
                var stream = typeof(Patch_LoadingTips).Assembly.GetManifestResourceStream(
                    "SlopWorld.LoadingTips"
                )
            )
            using (var reader = new System.IO.StreamReader(stream))
            {
                var tips = new List<string>();
                string line;
                while ((line = reader.ReadLine()) != null)
                    if (!string.IsNullOrWhiteSpace(line) && !line.StartsWith('#'))
                        tips.Add(line);
                return tips;
            }
        }

        // The persona core's hover bubble (CoreTip) shows one tip at a time.
        public static string RandomTip => Strip(Tips.RandomElement());

        // RandomTips draws without replacement. Twelve covers the shipped five-tip
        // prompt and prompts containing several `{{ random_tip }}` mentions.
        public const int TipBatch = 12;

        public static List<string> RandomTips(int n)
        {
            var pool = new List<string>();
            foreach (string tip in Tips)
                pool.Add(Strip(tip));
            var picked = new List<string>();
            for (int i = 0; i < n && pool.Count > 0; i++)
            {
                int at = Dice.Next(pool.Count);
                picked.Add(pool[at]);
                pool.RemoveAt(at);
            }
            return picked;
        }
    }
}
