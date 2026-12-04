using RimWorld;
using UnityEngine;
using Verse;

namespace SlopWorld
{
    // Run one opening scene for each new colony. Block map and UI input during the scene.
    // ModScenario supplies no starting pawns. This scene drops the core, then the agents.
    public class IntroDirector : GameComponent
    {
        const float FumeSeconds = 3f;

        // Pause after the fumes before agents land.
        const float SeedSeconds = 3f;

        // Allow time for session reconciliation, pod descent, and pod opening.
        const float BloomSeconds = 6f;

        // Place the core directly if its skyfaller does not land before this timeout.
        const float FallSeconds = 12f;

        // Game ticks between core vent effects.
        const int PuffInterval = 10;

        // Treat a game beyond this tick count as a loaded colony.
        const int FreshGameTicks = 2000;

        // Save the current scene phase.
        IntroPhase _phase = IntroPhase.Waiting;

        Map _map;

        // Each phase transition resets the flag and timer.
        bool _armed;
        float _at;

        // Restore scene holds from the saved phase before Eco can pause ticking.
        public static bool UiHidden { get; private set; }

        // Hold session reconciliation until the scene permits agent arrivals.
        public static bool AgentsHeld { get; private set; }

        // Reset static state so a new colony does not inherit a hidden UI or suspended arrivals.
        public IntroDirector(Game game)
        {
            UiHidden = false;
            AgentsHeld = false;
        }

        public static IntroDirector Current => Verse.Current.Game?.GetComponent<IntroDirector>();

        public bool PlayerHeld => IntroSceneState.PlayerHeld(_phase);
        public bool ArrivalsInProgress => _phase == IntroPhase.Bloom;

        Map TheMap => _map ?? (_map = Find.CurrentMap);

        // Advance these phases even when the game is paused.
        // A new colony starts paused until TimeKeeper resumes it. Scene delays use real time.
        public override void GameComponentUpdate()
        {
            switch (_phase)
            {
                case IntroPhase.Waiting:
                    TryBegin();
                    break;
                case IntroPhase.Fume:
                    WaitOnFumes();
                    break;
                case IntroPhase.Seed:
                    Release();
                    break;
                case IntroPhase.Bloom:
                    WaitOnBloom();
                    break;
            }
        }

        // Create pawns, buildings, and vent effects during game ticks.
        public override void GameComponentTick()
        {
            switch (_phase)
            {
                case IntroPhase.Core:
                    DropCore();
                    break;
                case IntroPhase.Fume:
                    Vent();
                    break;
            }
        }

        // Reset the timer and flag for the new phase.
        void Go(IntroPhase next, float hold = 0f)
        {
            _phase = next;
            _armed = false;
            _at = Time.realtimeSinceStartup + hold;
        }

        bool Held => Time.realtimeSinceStartup < _at;

        void TryBegin()
        {
            var map = TheMap;
            if (map == null)
                return;

            // Finish the scene for an existing colony. Restore the UI and permit agent arrivals.
            if (Find.TickManager.TicksGame > FreshGameTicks)
            {
                Finish();
                return;
            }

            UiHidden = true;
            AgentsHeld = true;
            BeginScene();
        }

        void BeginScene()
        {
            var map = TheMap;
            if (map == null)
            {
                Finish();
                return;
            }
            Find.CameraDriver?.JumpToCurrentMapLoc(map.Center);
            Go(IntroPhase.Core);
        }

        // Use an existing core if one is already on the map.
        void DropCore()
        {
            var map = TheMap;
            if (map == null)
            {
                Finish();
                return;
            }

            if (!_armed)
            {
                _armed = true;
                _at = Time.realtimeSinceStartup + FallSeconds;
                if (TheCore(map) == null)
                    Fall(map);
                return;
            }

            if (TheCore(map) == null)
            {
                if (Held)
                    return; // still on its way down
                // Place the core directly so the scene can continue.
                Log.Warning("[SlopWorld] Persona core never landed. Placing it.");
                Ground(map);
            }

            Go(IntroPhase.Fume, FumeSeconds);
        }

        // The skyfaller has no graphicData, so it draws the core that it carries.
        // Use ShipChunkIncoming to avoid the ground damage from the explosive variant.
        void Fall(Map map)
        {
            var cell = map.Center;

            try
            {
                var core = ThingMaker.MakeThing(ModDefOf.Ship_ComputerCore);
                GenSpawn.Spawn(
                    SkyfallerMaker.MakeSkyfaller(ThingDefOf.ShipChunkIncoming, core),
                    cell,
                    map
                );
            }
            catch (System.Exception e)
            {
                Log.Warning($"[SlopWorld] persona core skyfaller: {e.Message}");
                Ground(map);
            }
        }

        static void Ground(Map map)
        {
            try
            {
                GenSpawn.Spawn(ThingMaker.MakeThing(ModDefOf.Ship_ComputerCore), map.Center, map);
            }
            catch (System.Exception e)
            {
                Log.Warning($"[SlopWorld] persona core: {e.Message}");
            }
        }

        // Show core fumes before the agents arrive.
        void Vent()
        {
            if (Find.TickManager.TicksGame % PuffInterval != 0)
                return;
            GasFx.Fume(TheCore(TheMap));
        }

        void WaitOnFumes()
        {
            if (!Held)
                Go(IntroPhase.Seed);
        }

        // Release the player, pet, and agents after the fumes.
        void Release()
        {
            var map = TheMap;
            if (map == null)
            {
                Finish();
                return;
            }

            if (!_armed)
            {
                _armed = true;
                _at = Time.realtimeSinceStartup + SeedSeconds;
                return;
            }

            if (Held)
                return;

            // The player and workspace objects arrive even when the daemon has no agents.
            PlayerPawn.Current?.Arrive(map);
            Pets.Arrive(map);
            AgentsHeld = false; // the reconcile may drop the agents in now
            Go(IntroPhase.Bloom, BloomSeconds);
        }

        // Allow time to show arriving pods before restoring the UI.
        // AgentColony controls the arrival schedule.
        void WaitOnBloom()
        {
            if (!Held)
                Finish();
        }

        void Finish()
        {
            _phase = IntroPhase.Done;
            _map = null;
            UiHidden = false;
            AgentsHeld = false;
        }

        static Thing TheCore(Map map)
        {
            var found = map?.listerThings.ThingsOfDef(ModDefOf.Ship_ComputerCore);
            return found != null && found.Count > 0 ? found[0] : null;
        }

        public override void ExposeData()
        {
            base.ExposeData();
            Scribe_Values.Look(ref _phase, "introPhase", IntroPhase.Waiting);
            if (Scribe.mode == LoadSaveMode.PostLoadInit)
            {
                UiHidden = IntroSceneState.UiHidden(_phase);
                AgentsHeld = IntroSceneState.AgentsHeld(_phase);
            }
        }
    }
}
