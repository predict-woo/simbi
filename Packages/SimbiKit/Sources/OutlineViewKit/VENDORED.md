# Vendored: OutlineView

Copied verbatim from https://github.com/Sameesunkaria/OutlineView
(commit 661a32c6f6db1bbb4349048e3d0fcb6afa5a9d26, MIT — see LICENSE.txt).

Local changes, each marked with a `Local edit (see VENDORED.md)` comment:

- MenuOutlineView.swift (new file): per-row context-menu support —
  `MenuOutlineView` subclass, `OutlineViewController.setContextMenuProvider`,
  and the `OutlineView.contextMenu(_:)` modifier — plus unemphasized (gray)
  row selection: `QuietSelectionRowView` and the `quietRowSelection()`
  modifier — plus selection filtering: the `selectableRows(_:)` modifier
  makes rows failing the predicate unselectable, and a plain click on such
  a row toggles its expansion instead (via the outline view's click action)
  — plus row hover: the `hoverHighlight(color:cornerRadius:)` modifier
  paints a rounded fill under the pointer (`HoverHighlightRowView`, which
  `QuietSelectionRowView` subclasses; `MenuOutlineView` owns the pointer
  tracking and marks exactly one hovered row, so scrolling can't strand
  stale highlights) — plus keyboard focus: the `onReturnKey(_:)` modifier
  runs an action with the single selected element on plain Return or
  keypad Enter (`MenuOutlineView.keyDown`, `isPlainReturn`,
  `itemForReturnKey`), and `resignsFocusOnOutsideClick()` installs a local
  left-mouse-down monitor (while the outline is in a window) that clears
  the first responder when the focused outline sees a click outside its
  scroll view; the event always passes through, so a clicked text field
  still takes focus. Covered by
  `Tests/OutlineViewKitTests/MenuOutlineViewKeyboardTests`.
- OutlineViewController.swift: instantiates `MenuOutlineView` instead of
  `NSOutlineView`. Selection sync: `changeSelectedItem(to:)` keeps the
  highlight on the bound element. A new selection expands its collapsed
  ancestors and scrolls its row into view; "new" is judged against the
  delegate's `lastRevealedID`, which a momentary nil binding doesn't clear.
  A repeat of the same selection lights its row only when no row is
  selected (upstream latched the first miss and never retried), so it never
  re-expands a folder the user collapsed, undoes the user's scrolling, or
  overrides a row the user is mid-click on. Runs under the delegate's
  `isApplyingSelection` so none of it echoes back as a user selection.
  Covered by `Tests/OutlineViewKitTests/OutlineViewSelectionTests`.
- OutlineView.swift: stores/plumbs `contextMenuProvider`,
  `quietRowSelectionEnabled`, `selectionFilter`, `hoverHighlight`,
  `returnKeyAction`, and `resignsFocusOnOutsideClickEnabled`.
- OutlineViewDelegate.swift: `quietRowSelection` flag; row views use
  `QuietSelectionRowView` when it is set. `selectionFilter` predicate
  backing `outlineView(_:shouldSelectItem:)`. `hoverHighlight` style
  handed to the hover-capable row views. `isApplyingSelection` silences
  `outlineViewSelectionDidChange` during programmatic selection, and an
  empty-area click that deselects the bound element's visible row puts
  the highlight back. Upstream's `changeSelectedItem(to:in:)` moved into
  the controller.
- AdjustableSeparatorRowView.swift: dropped `final` so
  `QuietSelectionRowView` can subclass it.
- TreeMap.swift: removed a `TreeMap.Node: Equatable` extension that newer
  compilers reject as redundant; fixed a `private (set)` whitespace warning.
- OutlineViewDataSource.swift: stale-snapshot crash fix. NSOutlineView
  stores the item wrappers it was first handed (matched by id-based
  equality) and never swaps them for fresh ones, so with a key-path child
  source over value types a stored wrapper's children go stale; inserting
  a row into an expanded folder then crashed out-of-range during
  `endUpdates`. `numberOfChildrenOfItem`/`isItemExpandable`/`child:ofItem:`
  and the will-expand TreeMap update now resolve the current item from
  `items` by id (`currentItem(_:)`), falling back to the snapshot only for
  items no longer in the tree. Covered by `Tests/OutlineViewKitTests`.

The target compiles in Swift 5 language mode (pre-concurrency AppKit code);
keep upstream files otherwise unmodified so future diffs stay clean.
