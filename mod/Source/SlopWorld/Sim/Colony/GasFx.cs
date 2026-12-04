using RimWorld;
using UnityEngine;
using Verse;

namespace SlopWorld
{
    // Violet gas clouds for the persona core's intro fumes and agent pod arrivals.
    // Flecks use the map batch without spawning Things. Color lives in the definitions
    // because instanceColor combines with a separate fade alpha.
    public static class GasFx
    {
        static readonly System.Random VisualRandom = new System.Random();

        const float SlowestFleck = 0.35f;
        const float FastestFleck = 1.0f;

        // One hue per cloud; see Flecks.xml.
        static FleckDef Gas
        {
            get
            {
                switch (VisualRandom.Next(3))
                {
                    case 0:
                        return ModDefOf.SlopGasDeep;
                    case 1:
                        return ModDefOf.SlopGasWarm;
                    default:
                        return ModDefOf.SlopGas;
                }
            }
        }

        public static void Fume(Thing t) => At(t, count: 9, scale: 2.6f, speed: 0.40f, spread: 1.1f);

        public static void Arrive(Thing t) =>
            At(t, count: 24, scale: 2.8f, speed: 0.60f, spread: 1.1f);

        static void At(Thing t, int count, float scale, float speed, float spread)
        {
            var def = Gas;
            if (def == null || t == null || !t.Spawned)
                return;
            // PaneOverDraw skips map drawing while a terminal pane covers it.
            if (WorkspaceWindow.Covering)
                return;
            var map = t.Map;
            var loc = t.DrawPos;
            if (map == null || !GenView.ShouldSpawnMotesAt(loc, map))
                return;

            // Fleck creation consumes Rand; keep the gameplay stream intact.
            Rand.PushState(VisualRandom.Next());
            try
            {
                for (int i = 0; i < count; i++)
                {
                    var at =
                        loc
                        + new Vector3(Rand.Range(-spread, spread), 0f, Rand.Range(-spread, spread));
                    var d = FleckMaker.GetDataStatic(at, map, def, scale * Rand.Range(0.7f, 1.3f));
                    d.rotation = Rand.Range(0, 360);
                    d.rotationRate = Rand.Range(-9f, 9f);
                    d.velocityAngle = Rand.Range(0, 360);
                    d.velocitySpeed = speed * Rand.Range(SlowestFleck, FastestFleck);
                    map.flecks.CreateFleck(d);
                }
            }
            finally
            {
                Rand.PopState();
            }
        }
    }
}
