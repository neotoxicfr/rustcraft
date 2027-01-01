# Narrator: voice, moments, texts (26.3)

Clean-room spec, written from a reading of the decompiled 26.3 client (kept outside the repository). The
keys in `code` are translation keys of the language files; the texts themselves stay in the jar.

Code: `crates/rc-audio/src/speech.rs` (voice), `apps/client/src/narrator.rs` (rules),
`narrator_app.rs` (the application), one `narration.rs` per screen module.

---

## 1. Voice

| System | Synthesis |
|---|---|
| Windows | the classic speech synthesis of the system, default voice of the user |
| Linux | the `flite` library with its `kal16` voice, looked up when the program starts; absent = no voice |
| macOS | to be done with the macOS port |

- One voice, on its own thread. A text is either queued after the others or **cuts everything**: what is
  being said and what is waiting, unread chat messages included.
- An empty text is never said.
- Volume = master volume × "voice" category, read again for every sentence.
- `RUSTCRAFT_NARRATORLOG=1` writes every sentence said to the console.

## 2. The option, and who may talk

`narrator`: 0 off, 1 all, 2 chat, 3 system.

| Origin of the text | Said with | How |
|---|---|---|
| Message of a player | all, chat | queued |
| System message written in the chat, refused message, invalid respawn point | all, chat, system | queued |
| Other message of the game: above the hotbar, F3 feedback, screenshots, LAN opening, demo help | all, system | queued |
| Screens and immediate announcements (§ 8) | all, system | cuts everything |

Changing the option, by its button or its shortcut:

1. the voice is silenced, unless the new value is "off";
2. "`options.narrator`: value" is **always** said, even when it is turned off;
3. a system toast, of which there is only ever one: `narrator.toast.enabled` with the name of the value,
   `narrator.toast.disabled` alone for "off", or with `options.narrator.notavailable` without a voice.

Without a voice the buttons of the option are inactive and read `options.narrator.notavailable`.

## 3. Shortcut (Ctrl+B)

- The letter "b" of the keyboard layout, on press **and** on repeat.
- Needs a voice, `narratorHotkey`, and no one-line field being typed in. Only a field that belongs to the
  screen itself counts: inside a list (number of a game rule) the shortcut works while typing, and so it
  does in a book or a field of several lines.
- Creative inventory: the search tab makes its field take what is typed without giving it the focus of the
  screen. The shortcut works there until the field is clicked, then no more in that tab until the screen is
  laid out or opened again. Going through another tab changes nothing, even with Tab pressed there.
- Next value, saved, shown by the button of the open screen. The key then goes on to the screen or the game.
- Turning the narrator on over an open screen says the value, not the screen: what has been said is
  remembered even while the option is off (§ 5).

## 4. When a screen is read

| Event | Reading due in | Lifts the silence |
|---|---|---|
| Screen opened or shown again | at once, whole | then silence: 2 s, or without end if the last input is the keyboard |
| Key pressed or repeated | 200 ms | yes |
| Mouse button pressed | 200 ms | yes |
| Wheel | 200 ms | yes |
| Mouse moved | 750 ms | no |

- "The last input is the keyboard" = Tab or an arrow. A mouse button, pressed or released, ends it; moving
  the mouse or its wheel does not. It is forgotten when a screen is opened from the game.
- Each event replaces the previous deadline. One look per frame: deadline passed and silence over.
- Only what has changed is said (§ 5). Moving the mouse without a stop delays the reading without end.
- A screen that keeps its components (options, lists of worlds and servers, world creation) also keeps the
  component that was under the mouse on its last frame: coming back says the title and that component.

## 5. How the sentence is made

- Four kinds, in this order: title, position, hint (tooltip), usage. Within a kind the screen comes before
  its component. Everything is joined by ". ".
- A slot (kind and depth) already said is skipped while its content is the same as at the previous
  reading; it is said again after having been absent.
- Kept oddities: a usage made of several pieces is never recognised as said; of two texts put in the same
  slot only the last is said, each time; an empty text still adds its ". " (a tab without a hint, a screen
  without a title).

Which component, by default:

1. candidates: visible **and** active, a list or a bar of tabs counting for one;
2. the focused one if it is not the one read last; otherwise the one under the mouse; otherwise the focused;
3. with several candidates: `narrator.position.screen`, and `narration.component_list.usage` with the focus;
4. then its own texts. No component: `narrator.screen.usage`, except on waiting and progress screens.

The mouse is not known yet when a screen opens for the first time: opened with the mouse, it says its title
and `narrator.screen.usage`; opened with the keyboard, its first component.

## 6. What a component says

| Component | Title | Usage (focused / hovered) |
|---|---|---|
| Button | `gui.narrate.button` | `narration.button.usage.focused` / `.hovered` |
| Button with values | the same, "name: value" | `narration.cycle_button.usage.*` with the **next** value |
| Slider | `gui.narrate.slider` | `narration.slider.usage.*` |
| Checkbox | `gui.narrate.button` | `narration.checkbox.usage.*.check` or `.uncheck` |
| Text field | `gui.narrate.editBox` (label, content) | none |
| Tab | `gui.narrate.tab`, position `narrator.position.tab`, hint = text of the tab | `narration.tab_navigation.usage` if a tab has the focus |
| Difficulty lock | button, then `narrator.button.difficulty_lock.*` | that of a button |
| Item | `narration.item` | none |
| Fixed text, image, loading dots | nothing | nothing |

The bar of tabs (world creation, statistics) is the first element; the tab under the mouse is read, otherwise
the one shown. A tab gets the focus from Tab and the arrows (and at the opening of the statistics with the
keyboard). The bar can also have the focus of the screen while none of its tabs has it: it then counts as not
focused, and nothing of it is read unless it is under the mouse. This happens:

- when the statistics arrive, the bar being made again: whatever had the focus loses it;
- at the first click on a tab. A second one, on this tab or another, leaves it the focus.

Lists of settings: with the keyboard the focused row, with the mouse the one under it, otherwise the focused
one; `narrator.position.list` counts every row, headings included, then `narrator.position.object_list`
counts the components of the row, inactive ones included. Each row remembers the component it read last.

Lists of choices: the row under the mouse, otherwise the chosen one: `narrator.position.list`, the text of
the row (`narrator.select`), and `narration.selection.usage` if the list is focused.

A flat world layer whose block has no item (air; water and lava have their bucket) has an empty text: only its
rank is read.

## 7. Screens that add to their title

- Title and message: alerts, confirmations, disconnection, warnings, experiments, backups.
- Title screen: `narrator.screen.title`. Edited book: title and page. Read book: title, page, text of the
  page. End poem and credits: the whole text, at the opening.
- Containers: the title, then the ordinary rule. Each group of slots (those Tab crosses in one step) is an
  element, in the Tab order, read by its slot under the mouse, or with the focus after a key:
  `narration.slot.title.named` or `.named.located` with what it holds (`narration.slot.empty`,
  `narration.count_and_item`), its name (`narration.slot.name.*`: armour, offhand, furnace, brewing stand,
  mount) or that of its group (`narration.slot_group.*`; the screen's title for the slots of a container) and
  its place (`narrator.position.grid` in a full grid, `narrator.position.slot` otherwise, nothing when alone);
  the tooltip below the name; what the left button or Enter does (`narration.slot.usage.*`, `narration.crafter_slot.usage.*`),
  not to a spectator. A group with the focus tells the arrows that go through it.
- Trades, patterns of the loom, recipes of the stonecutter and enchantments: each list is one element, even
  empty, read by its button (its place in the list, or in a grid of 4 columns; `narrator.select` for the one
  chosen); with the focus it tells the arrows that go through it (`narration.group_navigation.usage.*`).
- Recipe book: in the Tab order, its tabs (as in § 6), its search field, its filter, the variants menu when it is
  open or else the recipes of the page, and the page arrows that can be used, each an element; then its button. The
  recipes are one grid of 5 columns, the variants one of the width of their menu, read by one recipe
  (`narration.recipe`, the tooltip below its name for the page); with the focus the menu also tells how to close it
  (`narration.recipe.usage.close`).
- Creative inventory: two rows of tabs, first, each an element while it has the tab shown or the mouse; the place
  of the tab is said with the name of the row (`narrator.position.tab.named`). The slots of the grid say their
  tab and their place in its whole list (`narration.creative_item.located`), the slot that destroys says only its
  name.
- No title (the sentence starts with ". "): connection, world loading, progress, poem, command block, jigsaw,
  game mode switcher.
- Chat: `chat_screen.title`, `chat_screen.usage`, and the text being typed by `chat_screen.message`.
- Command block: field, line break, suggestion, and the usage of the suggestions when the list is visible.
- Read again on its own: world loading every 2 s (whole percentage), a list of worlds or of F3 options that
  was filtered or read again, the "waiting for the server" screen when its button becomes active.

## 8. Announcements

At once:

| When | Text |
|---|---|
| Command suggestion chosen (the choice changes) | `narration.suggestion`, `narration.suggestion.tooltip` |
| Connecting, then every 2 s | `narrator.joining` |
| World loading closed | `narrator.ready_to_play` |
| Player list shown | `multiplayer.player.list.narration`: the names of the list, in its order, at most 80 |
| Mount or seat taken | `mount.onboard`, `mount.sit` |
| Jukebox song | `record.nowPlaying` |
| Creative toolbar saved | `inventory.hotbarSaved` |
| Player hidden or shown in the chat | the line written in the chat |
| Social interactions, tab chosen or search changed | `gui.socialInteractions.search_empty` if nobody matches the search and its field has not the focus, else `.empty_hidden` or `.empty_blocked` (conditions below) |

A tab of the social interactions acts before a click takes the focus from the search field, which has it from the
opening: "nobody found" is then not said. With the keyboard, or a second click, it is.

`.empty_hidden` is said when nobody at all is hidden, the players who left or belong to another server included:
if all of them are away, the text is drawn but not said. `.empty_blocked` is said when no player **online** is
blocked, as drawn. Both ignore the search.

Queued: F3 feedback, screenshots, opening, failure and closing of the local network (sent to our chat by the
integrated server, but messages of the client: shown and said whatever the chat visibility), demo help, server
found on the local network (`multiplayer.lan.server_found`, if its row is in view);
`block.minecraft.spawn.not_valid`, with the rights of a system message of the chat.

A text the client writes itself above the hotbar goes through `Chat::action_bar` and one it writes in the
chat through `Chat::add_client`: both are said without anything more to do.

## 9. Chat

- A message of a player is said by the "narration" half of its chat type, the one of the registry or the
  inline one (`chat.md` § 1.2); of origin `chat.type.text.narrate` (sender, content), `chat.type.emote` for
  an emote. A whisper one sends is said with one's own name.
- It is said when its line is **shown**: after the chat delay, never if it is filtered or its sender hidden.
- Content said: the one shown: with "only secure chat", the signed text, not the one decorated by the server;
  the filtered text if the server filtered a part of it. A refused message says `chat.validation_error`.
- A system message is said as it is written, `overlay` ones included. The packet of the action bar
  (`/title … actionbar`) is **not** said.

The integrated server gives the text along with its lines (`Event::ChatNarration`).

## 10. Start and end

- Option on and no voice at the start of the program: a box of the system (in English) offers to go on or to quit.
- First launch: the button of the narrator is focused if there is a voice; after 40 frames, the window being
  active, `accessibility.onboarding.screen.narrator` is said once, whatever the option.
- Leaving a world or a server, or going back to the configuration phase, silences the voice (option on).

## 11. Differences

- The welcome sentence of the first launch goes through the only voice, queued; in the game a second voice
  says it, over the first one if need be.
- No voice at the start, on Linux: a line in the console and the program goes on, without the box of § 10.
- Screens made of a single message: in the game the message is also a component that takes the focus, so it can
  be read again as such; here it is only the title. The same goes for the title of the first launch, which takes
  the focus before the button of the narrator.
- Statistics, Items list: its sort buttons and its items are read under the mouse only, the keyboard does not
  reach them.
- The date of a world is said without its time zone.
