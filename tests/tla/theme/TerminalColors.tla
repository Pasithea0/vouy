---------------------------- MODULE TerminalColors ----------------------------
(***************************************************************************)
(* The terminal's background while vouy shows a theme that sets one, with   *)
(* the terminal as a second actor.                                         *)
(*                                                                         *)
(* vouy sets the background with OSC 11 and gives it back with OSC 111. The  *)
(* bytes vouy writes reach the terminal in order (toTerm), and its replies   *)
(* reach vouy in order (toFx), so a reply to a query that vouy wrote before    *)
(* its own background describes the terminal's own, and a reply to one     *)
(* written after it is vouy's echo, whenever vouy reads it.                    *)
(*                                                                         *)
(* Code (src/):                                                            *)
(*   Frame        ui/render_engine/terminal_diff.zig writeThemeBackground: *)
(*                a frame sends the theme's background when the shadow     *)
(*                (core/terminal/engine.zig default_background) says the   *)
(*                terminal has another, and OSC 111 for a theme without.   *)
(*   Exit         core/app/app_lifecycle.zig normal and abnormal restore,  *)
(*                ui/ask_presentation.zig restoreTerminal at vouy ask's end, *)
(*                and giveBackTerminal on its close signals (SIGTERM,      *)
(*                SIGHUP; core/cli/cli_ask.zig closeFinish).               *)
(*   Suspend      app_lifecycle.zig suspendTerminalForJobControl, and vouy   *)
(*                ask's SIGTSTP handler (ask_presentation.zig giveback);   *)
(*                the shadow forgets what vouy set, so the resume frame sets *)
(*                it again.                                                *)
(*   Ris          vouy's own RIS (ESC c), as on a redraw that resets the     *)
(*                terminal. xterm, tmux, VTE, and kitty keep vouy's color    *)
(*                over it and others drop it, so the frame sets the        *)
(*                theme's color again or gives back the one vouy set         *)
(*                (terminal_diff.zig colorAfterReset).                     *)
(*   VouyRead       ui/terminal/theme_monitor.zig: a color-scheme report     *)
(*                (DEC 2031) and the OSC 11 reply to vouy's query.           *)
(*   ReadOnSwitch core/app/app_render_runtime.zig watchTerminalMode: a     *)
(*                switch out of a pin looks at the shadow and writes its   *)
(*                background query before its frame, and COLORFGBG's       *)
(*                guess waits for the answer (theme_monitor.zig            *)
(*                startBackgroundRead; VouyGuessDeadline).                   *)
(*   VouyGiveUp     theme_monitor.zig poll and failQuery: a query the        *)
(*                terminal never answered, as tmux does when it does not   *)
(*                know the outer terminal's background, ends at its        *)
(*                deadline (settleNotificationFallback).                   *)
(*   Observe      main.zig collectThemeFacts: vouy reads the shadow before   *)
(*                it decides on a report, and reads the terminal's own     *)
(*                background again once it gave its own back.              *)
(*   kind         "app" reports its own appearance, as the vouy app's        *)
(*                Ghostty does; "tmux" derives every report from the       *)
(*                pane's background, vouy's OSC 11 included, so vouy drops     *)
(*                reports there while it holds its background.             *)
(*   ProgramMode  core/shared/theme.zig backgroundLight: COLORFGBG for the *)
(*                programs vouy's agent starts.                              *)
(*   FillBase     ui/render.zig applyTheme: the background the message     *)
(*                fill tints.                                              *)
(*                                                                         *)
(* Kill -9 leaves the terminal with vouy's color until its next reset; no    *)
(* rule covers it, as vouy runs no code then.                                *)
(***************************************************************************)
EXTENDS Naturals, Sequences

CONSTANTS
    ResetOnSwitch,   \* a frame sends OSC 111 for a theme without a background
    ResetOnExit,     \* every controlled exit writes OSC 111
    ResetOnSuspend,  \* the suspend restore writes OSC 111
    ForgetOnSuspend, \* the suspend clears the shadow's record, so resume sets it again
    QueryWhileOwned, \* vouy asks the terminal's background (OSC 11 ?) while it holds its own
    TagAt,           \* "none": take every reply; "send": drop a reply to a query sent
                     \* while vouy held its background; "reply": drop it only when vouy holds
                     \* its background as the reply arrives
    ModeFromTheme,   \* COLORFGBG and the message fill follow the theme's background
    StartUnknown,    \* the startup probe may get no answer, so vouy guesses dark
    DropReportsInTmux, \* inside tmux, while vouy holds its background, vouy drops
                     \* color-scheme reports and does not rearm
    ReadOnRelease,   \* when vouy gives its background back, it reads the terminal's
                     \* own again (fence and OSC 11)
    ResetAfterRis,   \* a RIS frame to a theme without a background gives back the one
                     \* vouy set, for a terminal that keeps it over RIS
    EchoWaits,       \* inside tmux, while vouy holds its background, a report waits as
                     \* the mode of the query in flight, and the query's deadline
                     \* settles it, as the monitor did before it dropped the report
    DeadlineAfterRelease, \* also check a query's deadline after vouy gave its background
                     \* back: an echo tmux sent before that reads as the terminal's
                     \* report, which no design here can tell apart (open)
    Kinds,           \* the terminals to check: "app" reports its own appearance, as
                     \* the vouy app's Ghostty does; "tmux" derives every report from
                     \* the pane's background, which vouy's OSC 11 changes
    Faults,          \* allow kill -9, suspend, vouy's own RIS, and a query the terminal
                     \* never answers
    SwitchRead,      \* "now": a switch out of a pin writes its background query before
                     \* its frame; "deferred": the loop asks after the frame
    MaxSwitches, MaxFlips, MaxRearms

Colors == {"c1", "c2"}
ThemeLight == [c \in Colors |-> c = "c2"]
Names == {"plain", "pair", "solo"}

\* "plain" sets no background; "pair" has a dark variant on c1 and a light
\* variant on c2, as xmas-dark.json and xmas-light.json; "solo" is one dark
\* file on c1, as xmas.json, which loads in a light terminal too because it
\* brings its own background (src/core/themes/source.zig resolveFromDir).
Resolve(n, light) ==
    CASE n = "plain" -> "none"
      [] n = "pair" -> (IF light THEN "c2" ELSE "c1")
      [] OTHER -> "c1"

Msg(k, c, owned) == [k |-> k, c |-> c, owned |-> owned]
Reply(k, v, light, owned) == [k |-> k, v |-> v, light |-> light, owned |-> owned]

VARIABLES
    kind,        \* the terminal: "app" or "tmux"
    was_owned,   \* whether the shadow held vouy's background when vouy last looked
    notif_echo,  \* the waiting report came from vouy's own background
    vouy,          \* "running", "suspended", "exited", or "killed"
    name,        \* the theme setting
    want,        \* the background the shown theme sets, or "none"
    shadow,      \* what vouy's committed frames gave the terminal, or "none"
    term_bg,     \* the terminal's background: "own" or a color vouy set
    term_light,  \* the terminal's own mode
    toTerm,      \* bytes vouy wrote that the terminal has not read
    toFx,        \* replies the terminal sent that vouy has not read
    noted_known, \* vouy knows the terminal's mode
    noted_light, \* the terminal's mode, as vouy last learned it
    noted_bg,    \* the background vouy last read: "own" or, when wrong, a color vouy set
    notif,       \* a color-scheme report waiting for its OSC 11 reply: "none", or its mode
    lost,        \* 0; 1 once the terminal read an OSC 11 query it never answers;
                 \* 2 once that query's deadline passed
    guess,       \* COLORFGBG's mode, waiting for the read a switch out of a pin
                 \* started: "none", "dark", or "light"
    read_due,    \* a "deferred" switch left its read to the loop
    early,       \* a guess settled while the terminal could still answer
    switches, flips, rearms, faults

vars == <<kind, was_owned, notif_echo, vouy, name, want, shadow, term_bg, term_light, toTerm, toFx,
          noted_known, noted_light, noted_bg, notif, lost, guess, read_due, early, switches, flips,
          rearms, faults>>

Owned == shadow # "none"

Query == Msg("query", "none", Owned)

\* The mode a report gives: tmux reads the pane's background, vouy's color
\* included; the app reports its own appearance.
Scheme(bg) == IF kind = "tmux" /\ bg # "own" THEN ThemeLight[bg] ELSE term_light
ReportSource(bg) == IF kind = "tmux" THEN bg ELSE "own"
DropsReports == DropReportsInTmux /\ kind = "tmux" /\ Owned

\* vouy's guess when nothing said: dark.
GuessLight == noted_known /\ noted_light

TypeOK ==
    /\ vouy \in {"running", "suspended", "exited", "killed"}
    /\ name \in Names
    /\ want \in Colors \cup {"none"}
    /\ shadow \in Colors \cup {"none"}
    /\ term_bg \in Colors \cup {"own"}
    /\ term_light \in BOOLEAN
    /\ noted_known \in BOOLEAN /\ noted_light \in BOOLEAN
    /\ noted_bg \in Colors \cup {"own", "unknown"}
    /\ notif \in {"none", "dark", "light"}
    /\ lost \in 0..2
    /\ kind \in {"app", "tmux"} /\ was_owned \in BOOLEAN /\ notif_echo \in BOOLEAN
    /\ guess \in {"none", "dark", "light"} /\ read_due \in BOOLEAN /\ early \in BOOLEAN

Init ==
    /\ kind \in Kinds
    /\ was_owned = FALSE
    /\ notif_echo = FALSE
    /\ vouy = "running"
    /\ term_light \in BOOLEAN
    /\ term_bg = "own"
    \* The startup probe runs before vouy writes any color, so it reads the
    \* terminal's own background (theme_detection.zig detectTheme).
    /\ noted_known \in (IF StartUnknown THEN BOOLEAN ELSE {TRUE})
    /\ noted_light = (noted_known /\ term_light)
    /\ noted_bg = (IF noted_known THEN "own" ELSE "unknown")
    /\ name \in Names
    /\ want = Resolve(name, noted_known /\ term_light)
    /\ shadow = "none"
    /\ toTerm = <<>> /\ toFx = <<>>
    /\ notif = "none"
    /\ lost = 0
    /\ guess = "none" /\ read_due = FALSE /\ early = FALSE
    /\ switches = 0 /\ flips = 0 /\ rearms = 0 /\ faults = 0

---------------------------------------------------------------------------
\* vouy

\* A pin ("light", "dark", or "off") sets no background, so it is "plain"
\* here, and a launch with one never learns the terminal's mode.
LeavesPin == name = "plain" /\ ~noted_known

\* A switch out of a pin reads the terminal's mode, and COLORFGBG's guess, of
\* either mode, waits for its answer (theme_monitor.zig startBackgroundRead).
\* "now": vouy looks at the shadow and writes the query at once, before the
\* switch's frame can give the terminal a theme's background, so the reply
\* is the terminal's own; while the shadow holds vouy's background it asks
\* nothing. "deferred": the loop asks later (VouyAskDeferred).
ReadOnSwitch ==
    /\ guess' \in {"dark", "light"}
    /\ IF SwitchRead = "now"
         THEN /\ was_owned' = Owned
              /\ read_due' = FALSE
              /\ toTerm' = (IF Owned THEN toTerm ELSE Append(toTerm, Query))
                               \o <<Msg("scheme_query", "none", FALSE)>>
         ELSE /\ was_owned' = was_owned
              /\ read_due' = TRUE
              /\ toTerm' = Append(toTerm, Msg("scheme_query", "none", FALSE))

Switch(n) ==
    /\ vouy = "running" /\ switches < MaxSwitches
    /\ name' = n
    /\ want' = Resolve(n, GuessLight)
    /\ switches' = switches + 1
    /\ IF LeavesPin THEN ReadOnSwitch ELSE UNCHANGED <<was_owned, toTerm, guess, read_due>>
    /\ UNCHANGED <<lost, kind, notif_echo, vouy, shadow, term_bg, term_light, toFx,
                   noted_known, noted_light, noted_bg, notif, flips, rearms, faults, early>>

\* A frame gives the terminal what the theme wants when the shadow says it
\* has another. A frame cut before the color is the same as no frame: the
\* shadow takes exactly the bytes the terminal took (shadowAfterCut).
Frame ==
    /\ vouy = "running" /\ want # shadow
    /\ IF want = "none"
         THEN toTerm' = IF ResetOnSwitch THEN Append(toTerm, Msg("reset", "none", FALSE)) ELSE toTerm
         ELSE toTerm' = Append(toTerm, Msg("set", want, FALSE))
    /\ shadow' = want
    /\ UNCHANGED <<lost, kind, was_owned, notif_echo, vouy, name, want, term_bg, term_light, toFx,
                   noted_known, noted_light, noted_bg, notif, switches, flips, rearms, faults, guess, read_due, early>>

\* vouy looks at the shadow before it asks the terminal anything
\* (main.zig collectThemeFacts). When its background is gone, it reads the
\* terminal's own again: the bytes go after the reset, so the reply is real.
Observe ==
    /\ vouy = "running" /\ was_owned # Owned
    /\ was_owned' = Owned
    /\ toTerm' = IF was_owned /\ ReadOnRelease THEN Append(toTerm, Msg("query", "none", FALSE)) ELSE toTerm
    /\ UNCHANGED <<lost, kind, notif_echo, vouy, name, want, shadow, term_bg, term_light, toFx,
                   noted_known, noted_light, noted_bg, notif, switches, flips, rearms, faults, guess, read_due, early>>

\* vouy learned the terminal's mode: the shown theme follows it.
Settle(light, bg) ==
    /\ noted_known' = TRUE
    /\ noted_light' = light
    /\ noted_bg' = bg
    /\ want' = Resolve(name, light)
    /\ notif' = "none"
    /\ notif_echo' = FALSE
    /\ guess' = "none"

\* vouy decides on a report right after it looked at the shadow (Observe).
VouyReadScheme ==
    /\ vouy = "running" /\ was_owned = Owned /\ toFx # <<>> /\ Head(toFx).k = "scheme"
    /\ toFx' = Tail(toFx)
    /\ LET r == Head(toFx) IN
         CASE DropsReports /\ EchoWaits ->
                /\ notif' = IF r.light THEN "light" ELSE "dark"
                /\ notif_echo' = (r.v \in Colors)
                /\ toTerm' = toTerm
                /\ UNCHANGED <<lost, kind, was_owned, vouy, name, want, shadow, term_bg, term_light,
                               noted_known, noted_light, noted_bg, switches, flips, rearms,
                               faults, guess, read_due, early>>
           [] DropsReports ->
                \* tmux read vouy's own color for this report, so it changes nothing.
                /\ toTerm' = toTerm
                /\ UNCHANGED <<lost, kind, was_owned, notif_echo, vouy, name, want, shadow, term_bg,
                               term_light, noted_known, noted_light, noted_bg, notif, switches,
                               flips, rearms, faults, guess, read_due, early>>
           [] Owned /\ ~QueryWhileOwned ->
                \* The terminal would answer with vouy's own color, so vouy takes
                \* the report's mode and asks nothing.
                /\ Settle(r.light, IF r.v \in Colors THEN r.v ELSE noted_bg)
                /\ toTerm' = toTerm
                /\ UNCHANGED <<lost, kind, was_owned, vouy, name, shadow, term_bg, term_light, switches,
                               flips, rearms, faults, read_due, early>>
           [] OTHER ->
                /\ notif' = IF r.light THEN "light" ELSE "dark"
                /\ notif_echo' = (r.v \in Colors)
                /\ toTerm' = Append(toTerm, Query)
                /\ UNCHANGED <<lost, kind, was_owned, vouy, name, want, shadow, term_bg, term_light,
                               noted_known, noted_light, noted_bg, switches, flips, rearms,
                               faults, guess, read_due, early>>

Echo(r) ==
    CASE TagAt = "send" -> r.owned
      [] TagAt = "reply" -> Owned
      [] OTHER -> FALSE

VouyReadBackground ==
    /\ vouy = "running" /\ toFx # <<>> /\ Head(toFx).k = "bg"
    /\ toFx' = Tail(toFx)
    /\ LET r == Head(toFx) IN
         IF Echo(r)
           THEN IF notif = "none"
                  THEN UNCHANGED <<lost, kind, was_owned, notif_echo, vouy, name, want, shadow, term_bg,
                                   term_light, toTerm, noted_known, noted_light, noted_bg, notif,
                                   switches, flips, rearms, faults, guess, read_due, early>>
                  \* A color stands for "read from vouy's own background".
                  ELSE /\ Settle(notif = "light", IF notif_echo THEN "c1" ELSE noted_bg)
                       /\ UNCHANGED <<lost, kind, was_owned, vouy, name, shadow, term_bg, term_light,
                                      toTerm, switches, flips, rearms, faults, read_due, early>>
           ELSE /\ Settle(r.light, r.v)
                /\ UNCHANGED <<lost, kind, was_owned, vouy, name, shadow, term_bg, term_light, toTerm,
                               switches, flips, rearms, faults, read_due, early>>

\* A query the terminal never answers reaches its deadline once no bytes
\* wait unread (app_input_runtime.zig pollThemeMonitor), and the waiting
\* report settles. While reports are vouy's own echo, the waiting one may be
\* too, so it is dropped, as at the report.
VouyGiveUp ==
    /\ vouy = "running" /\ was_owned = Owned /\ lost = 1 /\ toFx = <<>>
    /\ Owned \/ DeadlineAfterRelease
    /\ lost' = 2
    /\ IF notif = "none" \/ (DropsReports /\ ~EchoWaits)
         THEN /\ notif' = "none" /\ notif_echo' = FALSE
              /\ UNCHANGED <<noted_known, noted_light, noted_bg, want, guess>>
         ELSE Settle(notif = "light", IF notif_echo THEN "c1" ELSE noted_bg)
    /\ UNCHANGED <<kind, was_owned, vouy, name, shadow, term_bg, term_light, toTerm, toFx,
                   switches, flips, rearms, faults, read_due, early>>

\* COLORFGBG's guess settles at its read's deadline, once the terminal has
\* nothing left to answer (theme_monitor.zig settleNotificationFallback).
VouyGuessDeadline ==
    /\ vouy = "running" /\ was_owned = Owned /\ guess # "none" /\ ~read_due /\ notif = "none"
    /\ toTerm = <<>> /\ toFx = <<>>
    /\ Settle(guess = "light", noted_bg)
    /\ UNCHANGED <<lost, kind, was_owned, vouy, name, shadow, term_bg, term_light, toTerm, toFx,
                   switches, flips, rearms, faults, read_due, early>>

\* The loop asks for the read a "deferred" switch left it, right after it
\* looked at the shadow (main.zig collectThemeFacts). By then the switch's
\* frame may have given the terminal vouy's background, so vouy asks nothing and
\* the guess settles at once, while the terminal may still answer.
VouyAskDeferred ==
    /\ vouy = "running" /\ read_due /\ was_owned = Owned
    /\ read_due' = FALSE
    /\ CASE ~Owned ->
              /\ toTerm' = Append(toTerm, Query)
              /\ UNCHANGED <<noted_known, noted_light, noted_bg, want, notif, notif_echo, guess,
                             early>>
         [] guess # "none" ->
              /\ Settle(guess = "light", noted_bg)
              /\ early' = (toTerm # <<>> \/ toFx # <<>>)
              /\ toTerm' = toTerm
         [] OTHER ->
              UNCHANGED <<toTerm, noted_known, noted_light, noted_bg, want, notif, notif_echo, guess,
                          early>>
    /\ UNCHANGED <<lost, kind, was_owned, vouy, name, shadow, term_bg, term_light, toFx,
                   switches, flips, rearms, faults>>

\* vouy turns the color-scheme report on again and asks for it (CSI ?996n).
Rearm ==
    /\ vouy = "running" /\ was_owned = Owned /\ rearms < MaxRearms /\ ~DropsReports
    /\ toTerm' = Append(toTerm, Msg("scheme_query", "none", FALSE))
    /\ rearms' = rearms + 1
    /\ UNCHANGED <<lost, kind, was_owned, notif_echo, vouy, name, want, shadow, term_bg, term_light,
                   toFx, noted_known, noted_light, noted_bg, notif, switches, flips, faults, guess, read_due, early>>

Exit ==
    /\ vouy = "running"
    /\ vouy' = "exited"
    /\ toTerm' = IF ResetOnExit THEN Append(toTerm, Msg("reset", "none", FALSE)) ELSE toTerm
    /\ UNCHANGED <<lost, kind, was_owned, notif_echo, name, want, shadow, term_bg, term_light, toFx,
                   noted_known, noted_light, noted_bg, notif, switches, flips, rearms, faults, guess, read_due, early>>

Kill ==
    /\ Faults /\ vouy \in {"running", "suspended"}
    /\ vouy' = "killed"
    /\ UNCHANGED <<lost, kind, was_owned, notif_echo, name, want, shadow, term_bg, term_light, toTerm,
                   toFx, noted_known, noted_light, noted_bg, notif, switches, flips, rearms,
                   faults, guess, read_due, early>>

Suspend ==
    /\ Faults /\ vouy = "running" /\ faults < 1
    /\ vouy' = "suspended"
    /\ toTerm' = IF ResetOnSuspend THEN Append(toTerm, Msg("reset", "none", FALSE)) ELSE toTerm
    /\ shadow' = IF ForgetOnSuspend THEN "none" ELSE shadow
    /\ faults' = faults + 1
    /\ UNCHANGED <<lost, kind, was_owned, notif_echo, name, want, term_bg, term_light, toFx,
                   noted_known, noted_light, noted_bg, notif, switches, flips, rearms, guess, read_due, early>>

\* Resume asks for the color scheme again, since the suspend turned the
\* report off and the terminal may have flipped meanwhile.
Resume ==
    /\ vouy = "suspended"
    /\ vouy' = "running"
    /\ toTerm' = IF DropsReports THEN toTerm ELSE Append(toTerm, Msg("scheme_query", "none", FALSE))
    /\ UNCHANGED <<lost, kind, was_owned, notif_echo, name, want, shadow, term_bg, term_light, toFx,
                   noted_known, noted_light, noted_bg, notif, switches, flips, rearms, faults, guess, read_due, early>>

\* vouy's own RIS (ESC c) starts a frame, which then sets the theme's
\* background again in the same write, or gives back the one vouy set
\* (terminal_diff.zig composeWireFrame, colorAfterReset).
AfterRis ==
    IF want # "none" THEN <<Msg("set", want, FALSE)>>
    ELSE IF ResetAfterRis /\ shadow # "none" THEN <<Msg("reset", "none", FALSE)>>
    ELSE <<>>

Ris ==
    /\ Faults /\ vouy = "running" /\ faults < 1
    /\ toTerm' = Append(toTerm, Msg("ris", "none", FALSE)) \o AfterRis
    /\ shadow' = want
    /\ faults' = faults + 1
    /\ UNCHANGED <<lost, kind, was_owned, notif_echo, vouy, name, want, term_bg, term_light, toFx,
                   noted_known, noted_light, noted_bg, notif, switches, flips, rearms, guess, read_due, early>>

---------------------------------------------------------------------------
\* The terminal

Report(bg) == Reply("scheme", ReportSource(bg), Scheme(bg), FALSE)

\* tmux tells a program with the report on when its pane's mode changes,
\* also when the program's own OSC 11 or OSC 111 changed it.
Notify(old_bg, new_bg) ==
    IF kind = "tmux" /\ vouy = "running" /\ Scheme(old_bg) # Scheme(new_bg)
      THEN Append(toFx, Report(new_bg)) ELSE toFx

TermRead ==
    /\ toTerm # <<>>
    /\ toTerm' = Tail(toTerm)
    /\ LET m == Head(toTerm) IN
         CASE m.k = "set" -> /\ term_bg' = m.c /\ toFx' = Notify(term_bg, m.c) /\ faults' = faults /\ lost' = lost
           [] m.k = "reset" -> /\ term_bg' = "own" /\ toFx' = Notify(term_bg, "own") /\ faults' = faults /\ lost' = lost
           \* tmux keeps vouy's color over RIS, as xterm, VTE, and kitty do; the vouy
           \* app's terminal may drop it.
           [] m.k = "ris" ->
                /\ faults' = faults /\ lost' = lost
                /\ \E bg \in (IF kind = "tmux" THEN {term_bg} ELSE {term_bg, "own"}) :
                       /\ term_bg' = bg /\ toFx' = Notify(term_bg, bg)
           [] m.k = "query" ->
                /\ term_bg' = term_bg
                /\ \/ /\ toFx' = Append(toFx, Reply("bg", term_bg,
                                                    IF term_bg = "own" THEN term_light ELSE ThemeLight[term_bg],
                                                    m.owned))
                      /\ faults' = faults /\ lost' = lost
                   \* tmux may never answer, as when it does not know the outer
                   \* terminal's background.
                   \/ /\ Faults /\ kind = "tmux" /\ faults < 1
                      /\ toFx' = toFx /\ faults' = faults + 1 /\ lost' = 1
           [] m.k = "scheme_query" ->
                /\ term_bg' = term_bg
                /\ toFx' = IF vouy \in {"exited", "killed"} THEN toFx ELSE Append(toFx, Report(term_bg))
                /\ faults' = faults /\ lost' = lost
    /\ UNCHANGED <<kind, was_owned, notif_echo, vouy, name, want, shadow, term_light, noted_known,
                   noted_light, noted_bg, notif, switches, flips, rearms, guess, read_due, early>>

\* The person flips the terminal between light and dark. While vouy runs, the
\* report tells it; tmux tells only when the pane shows its own background.
TermFlip ==
    /\ flips < MaxFlips
    /\ term_light' = ~term_light
    /\ toFx' = IF vouy = "running" /\ (kind = "app" \/ term_bg = "own")
                 THEN Append(toFx, Reply("scheme", "own", ~term_light, FALSE)) ELSE toFx
    /\ flips' = flips + 1
    /\ UNCHANGED <<lost, kind, was_owned, notif_echo, vouy, name, want, shadow, term_bg, toTerm,
                   noted_known, noted_light, noted_bg, notif, switches, rearms, faults, guess, read_due, early>>

Next ==
    \/ \E n \in Names : Switch(n)
    \/ Frame \/ Observe \/ VouyReadScheme \/ VouyReadBackground \/ VouyGiveUp \/ Rearm
    \/ VouyGuessDeadline \/ VouyAskDeferred
    \/ Exit \/ Kill \/ Suspend \/ Resume \/ Ris
    \/ TermRead \/ TermFlip

Spec == Init /\ [][Next]_vars

---------------------------------------------------------------------------
\* What the person sees

\* COLORFGBG for the agent's programs: "dark", "light", or "inherit" when vouy
\* does not know and passes the inherited value on.
ProgramMode ==
    IF ModeFromTheme /\ want # "none" THEN (IF ThemeLight[want] THEN "light" ELSE "dark")
    ELSE IF noted_known THEN (IF noted_light THEN "light" ELSE "dark")
    ELSE "inherit"

ShownLight == IF want # "none" THEN ThemeLight[want] ELSE GuessLight

FillBase == IF ModeFromTheme /\ want # "none" THEN want ELSE noted_bg

Quiet == toTerm = <<>> /\ shadow = want

\* Every controlled exit, every suspend, and every switch to a theme without
\* a background gives the terminal its own background back.
GivesBack ==
    /\ (vouy \in {"exited", "suspended"} /\ toTerm = <<>>) => term_bg = "own"
    /\ (vouy = "running" /\ want = "none" /\ Quiet) => term_bg = "own"

\* vouy never takes its own background for the terminal's.
NoOwnEcho == noted_bg \notin Colors

\* While vouy shows a background, the theme's type is the one mode: the colors
\* vouy draws, the mode its programs get, and the background the fill tints.
OneMode ==
    (vouy = "running" /\ want # "none") =>
        /\ ShownLight = ThemeLight[want]
        /\ ProgramMode = (IF ThemeLight[want] THEN "light" ELSE "dark")
        /\ FillBase = want

\* Once its frame is out, the terminal shows the theme's background, after a
\* resume and after vouy's own RIS too.
Shows == (vouy = "running" /\ Quiet) => term_bg = (IF want = "none" THEN "own" ELSE want)

\* With nothing in flight, vouy knows the terminal's real mode: always in the
\* app, and in tmux once vouy shows no background of its own, as tmux tells
\* nothing of the outer terminal while the pane shows vouy's. A terminal that
\* left a query unanswered may have kept a flip from vouy.
Follows ==
    (vouy = "running" /\ toFx = <<>> /\ toTerm = <<>> /\ notif = "none" /\ noted_known /\ lost = 0
        /\ was_owned = Owned /\ (kind = "app" \/ ~Owned))
        => noted_light = term_light

\* COLORFGBG's guess settles only once the terminal has nothing left to
\* answer, so a reply or a report never redraws the theme the guess drew.
GuessLast == ~early

Invariants == TypeOK /\ GivesBack /\ NoOwnEcho /\ OneMode /\ Shows /\ Follows /\ GuessLast
=============================================================================
