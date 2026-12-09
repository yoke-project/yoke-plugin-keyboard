# keyboard

A Yoke Plugin for the keyboard's layouts as Hyprland holds them: which are given, which is active, and
going from one to another. Nothing is read on a clock: the layouts are read again at Hyprland's
`activelayout` and `configreloaded` events, and after every command.

| | |
| --- | --- |
| questions | `keyboard.status`, `keyboard.layouts` |
| streams | `keyboard.status`: the same record, at every change |
| commands | `keyboard.layout.switch` `{to?: "next"\|"prev", index?}` · `keyboard.layouts.set` `{layouts: [{layout, variant}], options?}` |

Every payload is JSON and states `schema`.

## The status

A question and a stream of the same record, with a `sequence`. It states whether Hyprland is `available`
(and a `reason` where not), the main keyboard's `layouts` (`[{layout, variant}]`), the `active` one by its
place and its `active_name` as XKB names it, the XKB `options`, and every keyboard (`name`, `main`,
`layout`, `variant`, `active`, `active_name`).

## The question `keyboard.layouts`

Every layout XKB knows, from its rules' list (`/usr/share/X11/xkb/rules/evdev.lst`, or `--rules`):
`[{layout, name, variants: [{variant, name}]}]`, for a person to choose among.

## The commands

`keyboard.layout.switch` goes to the `next` layout (by default), the `prev`ious one, or the one at `index`,
on every keyboard. `keyboard.layouts.set` gives the keyboards other layouts and, where named, XKB options,
through Hyprland's configuration (`hl.config`): they last until the configuration is read again, since what
is kept for good is the person's configuration.

`--instance <signature>` names the Hyprland instance; without it, the newest running one of the account.

Licensed under the Apache License 2.0.
