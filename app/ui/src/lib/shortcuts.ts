// The keyboard shortcuts the app has, as the sheet in the top bar lists them (ADR-0036 stage
// 6). Each line is a shortcut some component really handles: a new one is added here in the
// same change as its handler, and one that is removed leaves this list with it.

export interface Shortcut {
  /** Ways to do it; each is the keys pressed together. "Mod" is Ctrl, ⌘ on a Mac. */
  keys: string[][];
  does: string;
}

export interface ShortcutGroup {
  where: string;
  /** What has to be true for the keys to act (where the focus is). */
  when?: string;
  items: Shortcut[];
}

export const SHORTCUTS: ShortcutGroup[] = [
  {
    where: "Anywhere",
    items: [
      { keys: [["Mod", "K"]], does: "To the search box: your cases, or an address or transaction id to look up." },
      { keys: [["Mod", "/"]], does: "This list." },
      { keys: [["Esc"]], does: "Closes what is open over the page: search results, the meaning of a word, this list." },
      { keys: [["Tab"], ["Shift", "Tab"]], does: "To the next control, or the one before. Enter or Space presses the one in focus." },
    ],
  },
  {
    where: "Search box",
    when: "While typing in the box at the top.",
    items: [
      { keys: [["↓"], ["↑"]], does: "Through the results." },
      { keys: [["Enter"]], does: "Opens the result chosen. With no results listed, looks the text up as an address or transaction id." },
    ],
  },
  {
    where: "Trace graph",
    when: "With the graph in focus: click it, or Tab to it.",
    items: [
      { keys: [["→"]], does: "To where the funds went next (the largest amount when there are several)." },
      { keys: [["←"]], does: "Back towards where the funds came from." },
      { keys: [["↑"], ["↓"]], does: "The address above or below in the same column." },
      { keys: [["Enter"]], does: "Opens a selected group of addresses." },
      { keys: [["F"]], does: "Brings what is selected into view (an address, a transfer, or where the selected lead ends); the whole graph when nothing is selected." },
      { keys: [["R"]], does: "Lays the graph out again (addresses you moved go back), as “Reset layout” does." },
      { keys: [["Esc"]], does: "Clears the selection." },
    ],
  },
  {
    where: "Trace board",
    items: [
      { keys: [["←"], ["→"]], does: "On the Story, River, Graph, Route and Timeline tabs: the tab before or after." },
      { keys: [["Home"], ["End"]], does: "On the Story, River, Graph, Route and Timeline tabs: the first or the last tab." },
      { keys: [["↑"], ["↓"]], does: "In the list of leads: the lead above or below, and selects it." },
      { keys: [["Home"], ["End"]], does: "In the list of leads: the first or the last lead." },
      { keys: [["Esc"]], does: "In the list of leads: clears the selection." },
    ],
  },
  {
    where: "Bars between panels",
    when: "With a bar in focus (Tab to it): the one beside the results panel, the one under the details, or (Advanced) the one above the view under the graph.",
    items: [
      { keys: [["←"], ["→"]], does: "Beside the results panel: makes it wider or narrower." },
      { keys: [["↑"], ["↓"]], does: "Under the details: gives them less or more of the panel. Above the view under the graph: makes that view taller or shorter." },
      { keys: [["Home"], ["End"]], does: "The smallest or the largest size." },
      { keys: [["Enter"]], does: "Back to the size it had before any change." },
    ],
  },
  {
    where: "Case notes",
    when: "While writing a note.",
    items: [{ keys: [["Mod", "Enter"]], does: "Saves the note." }],
  },
];

/** A key as the sheet prints it on this computer. */
export function keyName(key: string, mac: boolean): string {
  if (key === "Mod") return mac ? "⌘" : "Ctrl";
  return key;
}

/** True on Apple computers, where ⌘ takes the place of Ctrl in shortcuts. */
export function isMac(platform: string = typeof navigator === "undefined" ? "" : navigator.platform): boolean {
  return /^(Mac|iPhone|iPad|iPod)/i.test(platform);
}

/** The keys that open the sheet: Ctrl+/ (⌘/). Not a bare character: typing must never open it. */
export function opensSheet(e: { key: string; code?: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean }): boolean {
  if (!(e.ctrlKey || e.metaKey) || e.altKey) return false;
  // "/" needs Shift on many keyboards, and Shift with the key that has "/" gives "?" on others.
  return e.key === "/" || e.key === "?" || e.code === "Slash";
}

/** What the graph does for a bare letter key while it has the focus (null: nothing). */
export function graphKey(e: { key: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean }): "frame" | "relayout" | null {
  if (e.ctrlKey || e.metaKey || e.altKey) return null;
  const k = e.key.toLowerCase();
  return k === "f" ? "frame" : k === "r" ? "relayout" : null;
}
