# High-pace stress scenarios

Sequences for `oneios-tool phone inject seq --file FILE` (`docs/building.md` section 6). Each runs as one script on
the phone, so the gestures follow each other at the pace written, not an adb round trip's. Coordinates are percent
of the screen on the S25 Ultra's iOS 27 home screen layout (stock icon grid: Notes 38.3 47.8, Clock 61.7 47.8,
Settings 84.7 70.9, Camera 84.4 37); check them against a screenshot on another layout.

Run each under a screen recording and compare `oneios-tool screen-frames` (p50, p95, max, frames over 50 ms) with
xnuhost's `frame: 10 s` lines. The owner's bar: smooth in every scenario, not only in slow swipes.

| File | What | Start from |
|---|---|---|
| `home.seq` | Home pages, Spotlight, Control Center, Notification Center back to back, 3 passes of about 2.5 s | the home screen, first page |
| `appspam.seq` | An app opened and closed 4 times in about 2 s, for Settings, Notes and Clock | the home screen, first page |
| `instagram.seq` | Instagram's feed flicked down and up at high pace | Instagram's feed |
| `telegram.seq` | A Telegram chat opened, flicked, closed with the edge swipe, 4 times, then fast flicks | Telegram's chat list |
| `extreme-home.seq` | The same areas at 30-60 ms between 60-90 ms flicks, 6 passes, then App Library flick bursts (the App Library is left 450 ms to settle first: until 2026-12-13 (combo1) it was 150 ms, its 16 flicks each caught the page snap still settling and iOS drew 2-3 frames per flick and nothing for ~90 ms between, 14 of H3's 15 intervals over 50 ms in combo1; compare H3 only with runs of the same file) | the home screen, first page |
| `extreme-appspam.seq` | Settings opened and closed 6 times in about 2 s, six different apps in a row (Notes, Clock, Settings, Photos, Maps, App Store) 3 times, then 16 flicks between recent apps along the bottom edge | the home screen, first page |
| `extreme-instagram.seq` | 40 feed flicks 30 ms apart, the tabs hopped (never the paper plane), Reels and the search grid flicked | Instagram's feed |
| `extreme-telegram.seq` | The chat list flicked hard, a read-only channel and Saved Messages opened, flicked and left 5 times each, the tabs hopped; nothing typed or sent | Telegram's chat list (check the rows' y first) |
| `extreme-chaos.seq` | App bursts, Control Center, Spotlight and page flicks mixed, 4 passes of about 2.5 s | the home screen, first page |

## The bar

A scenario passes only with all of these in its `screen-frames` (whole screen, `--roi 0,0,1,1`): p95 at most
17 ms, no frame over 100 ms, at most 2 frames over 50 ms. Everything is "smooth" only when every scenario here,
the `extreme-` ones included, passes on the same boot. Note the `injected ... in N ms` line too: if it is much
longer than the waits and flicks add up to, the phone could not keep up with the touches.

Runs before 2026-12-13 (ig5, perf2, and any run with an older oneios-tool) injected each swipe 2-3 times slower than written: a forked `usleep`
after every frame put the frames 23-50 ms apart, and iOS redraws a page, Control Center or Notification Center under
a finger only when a frame comes, so their p95 and >50 ms counts in swipes measured the injector. Since then frames
are paced by deadline and at least 120 a second (`tools/oneios-tool/README.md` "The pace of injected frames"); compare
only runs made with the same `oneios-tool`, and check xnuhost's `input: touch: ... a frame every` (8-9 ms now).
