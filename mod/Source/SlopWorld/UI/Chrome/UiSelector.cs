using System;
using System.Collections.Generic;
using System.Linq;
using RimWorld;
using UnityEngine;
using Verse;

namespace SlopWorld
{
    public sealed class SelectorOption
    {
        public readonly string Label;
        public readonly Action Choose;
        public readonly bool Enabled;

        // Non-null children make this row open a nested menu instead of choosing a value.
        public readonly Func<IEnumerable<SelectorOption>> Children;

        public SelectorOption(string label, Action choose, bool enabled = true)
        {
            Label = label;
            Choose = choose;
            Enabled = enabled;
        }

        public SelectorOption(string label, Func<IEnumerable<SelectorOption>> children)
        {
            Label = label;
            Choose = () => { };
            Enabled = true;
            Children = children;
        }

        internal FloatMenuOption ToMenuOption()
        {
            if (Children != null)
            {
                var children = Children;
                return new UiSubmenu(
                    Label,
                    () => children().Select(child => child.ToMenuOption()).ToList()
                );
            }
            return new FloatMenuOption(Label, Choose) { Disabled = !Enabled };
        }
    }

    // One labelled selector pattern for forms. The same box determines both measured menu
    // width and screen anchor, including custom and disabled options.
    public static class UiSelector
    {
        // Anchors are in screen coordinates so menus can be reopened outside the source GUI group.
        // Filters keep their natural menu width; single-value fields match the source box.
        public static UiMenu Menu(
            List<FloatMenuOption> options,
            Rect screenBox,
            bool matchWidth = true
        ) =>
            new UiMenu(
                options,
                new Vector2(screenBox.x, screenBox.yMax),
                selector: true,
                selectorWidth: matchWidth ? screenBox.width : 0f
            );

        public static Rect ScreenBox(Rect box) =>
            new Rect(UiControls.MenuAt(box) - new Vector2(0f, box.height), box.size);

        // A compact form row with a flexible label and an aligned, right-hand selector.
        public static bool DrawRow(
            Listing_Standard listing,
            string caption,
            string value,
            IEnumerable<SelectorOption> source,
            out Rect box,
            string tip = null,
            bool enabled = true,
            float selectorWidth = 200f
        ) =>
            DrawMenuRow(
                listing,
                caption,
                value,
                () =>
                    (source ?? Enumerable.Empty<SelectorOption>())
                        .Select(option => option.ToMenuOption())
                        .ToList(),
                out box,
                tip,
                enabled,
                selectorWidth
            );

        public static void MultiSelectRow(
            Listing_Standard listing,
            string caption,
            List<(string Label, Func<bool> Selected, Action Toggle)> choices,
            bool enabled = true,
            string summary = null
        )
        {
            string value =
                summary
                ?? string.Join(
                    ", ",
                    choices.Where(o => o.Selected()).Select(o => o.Label).DefaultIfEmpty("None")
                );
            DrawMenuRow(
                listing,
                caption,
                value,
                () =>
                    choices
                        .Select(o =>
                            (FloatMenuOption)
                                new UiLayout.ToggleOption(
                                    o.Label,
                                    o.Selected(),
                                    o.Toggle,
                                    o.Selected
                                )
                        )
                        .ToList(),
                out _,
                value,
                enabled,
                200f
            );
        }

        static bool DrawMenuRow(
            Listing_Standard listing,
            string caption,
            string value,
            Func<List<FloatMenuOption>> options,
            out Rect box,
            string tip,
            bool enabled,
            float selectorWidth
        )
        {
            var row = listing.GetRect(Mathf.Max(UiTheme.RowH, UiTheme.CompactH));
            float width = Mathf.Min(selectorWidth, row.width * 0.5f);
            box = new Rect(row.xMax - width, row.y, width, row.height);
            using (WidgetState.Save())
            {
                GUI.color = enabled ? UiTheme.Name : UiTheme.Fade(UiTheme.Name, 0.5f);
                UiText.RowLabel(
                    new Rect(row.x, row.y, Mathf.Max(0f, box.x - row.x - UiTheme.GapS), row.height),
                    caption
                );
            }
            listing.Gap(UiTheme.GapS);
            if (!UiControls.SelectInline(box, value, tip, enabled))
                return false;

            Find.WindowStack.Add(Menu(options(), ScreenBox(box)));
            return true;
        }

        public static bool DrawInline(
            Rect box,
            string value,
            Func<List<FloatMenuOption>> options,
            Action<UiMenu> openMenu = null
        )
        {
            if (!UiControls.SelectInline(box, value))
                return false;
            var menu = Menu(options(), ScreenBox(box));
            if (openMenu != null)
                openMenu(menu);
            else
                Find.WindowStack.Add(menu);
            return true;
        }

        // Stable label catalogs let forms measure without constructing menu actions.
        // Width is still resolved with current text metrics and bounded by the form.
        public static bool Draw(
            Listing_Standard listing,
            string caption,
            string value,
            IEnumerable<string> labels,
            Func<List<FloatMenuOption>> options,
            out Rect box,
            string tip = null
        )
        {
            var rect = listing.GetRect(UiTheme.LineH + UiTheme.GapXS + UiTheme.CompactH);
            bool pressed = UiControls.Select(
                rect,
                caption,
                value,
                out box,
                tip,
                forcedWidth: UiMenu.WidthFor(new[] { value }.Concat(labels), rect.width)
            );
            listing.Gap(UiTheme.GapS);
            if (!pressed)
                return false;
            Find.WindowStack.Add(Menu(options(), ScreenBox(box)));
            return true;
        }

        public static bool Draw(
            Rect rect,
            string caption,
            string value,
            IEnumerable<FloatMenuOption> source,
            out Rect box,
            string tip = null,
            bool enabled = true,
            bool open = false,
            Action<UiMenu> openMenu = null
        )
        {
            var options = (source ?? Enumerable.Empty<FloatMenuOption>()).ToList();
            bool pressed = UiControls.Select(
                rect,
                caption,
                value,
                out box,
                tip,
                enabled,
                open,
                Mathf.Max(
                    UiMenu.WidthFor(new[] { value }, rect.width),
                    UiMenu.WidthFor(options, rect.width)
                )
            );
            if (!pressed)
                return false;

            var popup = Menu(options, ScreenBox(box));
            if (openMenu != null)
                openMenu(popup);
            else
                Find.WindowStack.Add(popup);
            return true;
        }

        public static bool Draw(
            Rect rect,
            string caption,
            string value,
            IEnumerable<SelectorOption> source,
            out Rect box,
            string tip = null,
            bool enabled = true,
            bool open = false,
            Action<UiMenu> openMenu = null
        )
        {
            var options = (source ?? Enumerable.Empty<SelectorOption>()).ToList();
            bool pressed = UiControls.Select(
                rect,
                caption,
                value,
                out box,
                tip,
                enabled,
                open,
                UiMenu.WidthFor(
                    new[] { value }.Concat(options.Select(option => option.Label)),
                    rect.width
                )
            );
            if (!pressed)
                return false;

            var menu = options.Select(option => option.ToMenuOption()).ToList();
            var popup = Menu(menu, ScreenBox(box));
            if (openMenu != null)
                openMenu(popup);
            else
                Find.WindowStack.Add(popup);
            return true;
        }

        public static bool Draw(
            Listing_Standard listing,
            string caption,
            string value,
            IEnumerable<FloatMenuOption> source,
            out Rect box,
            string tip = null,
            bool enabled = true,
            bool open = false,
            Action<UiMenu> openMenu = null
        )
        {
            var rect = listing.GetRect(UiTheme.LineH + UiTheme.GapXS + UiTheme.CompactH);
            bool pressed = Draw(
                rect,
                caption,
                value,
                source,
                out box,
                tip,
                enabled,
                open,
                openMenu
            );
            listing.Gap(UiTheme.GapS);
            return pressed;
        }

        public static bool Draw(
            Listing_Standard listing,
            string caption,
            string value,
            IEnumerable<SelectorOption> source,
            out Rect box,
            string tip = null,
            bool enabled = true,
            bool open = false,
            Action<UiMenu> openMenu = null
        )
        {
            var rect = listing.GetRect(UiTheme.LineH + UiTheme.GapXS + UiTheme.CompactH);
            bool pressed = Draw(
                rect,
                caption,
                value,
                source,
                out box,
                tip,
                enabled,
                open,
                openMenu
            );
            listing.Gap(UiTheme.GapS);
            return pressed;
        }
    }
}
