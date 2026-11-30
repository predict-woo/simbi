import Cocoa
import SwiftUI

// Local addition to the vendored package (see VENDORED.md): per-row context
// menus, which upstream OutlineView does not support.

/// `NSOutlineView` subclass that vends a context menu for the clicked row
/// (or for the empty area below the rows, passing `nil`).
final class MenuOutlineView: NSOutlineView {
    var menuProvider: ((Any?) -> NSMenu?)?

    /// When set, a click on a row the delegate refuses to select
    /// (`outlineView(_:shouldSelectItem:)`) toggles the row's expansion
    /// instead. Disclosure-triangle clicks never reach the click action,
    /// so they keep their native single toggle.
    var togglesUnselectableRowsOnClick = false

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        target = self
        action = #selector(handleClick)
    }

    required init?(coder: NSCoder) { nil }

    override func menu(for event: NSEvent) -> NSMenu? {
        guard let menuProvider else { return super.menu(for: event) }
        let point = convert(event.locationInWindow, from: nil)
        let row = row(at: point)
        return menuProvider(row >= 0 ? item(atRow: row) : nil)
    }

    // MARK: Return key (local edit, see VENDORED.md)

    /// Called with the single selected row's item on plain Return or keypad
    /// Enter. Returning `true` consumes the key; `false` falls through to
    /// AppKit's default handling.
    var returnKeyHandler: ((Any) -> Bool)?

    /// Return (36) or keypad Enter (76) with no Command, Option, Control,
    /// or Shift held.
    static func isPlainReturn(keyCode: UInt16, modifierFlags: NSEvent.ModifierFlags) -> Bool {
        let blocking: NSEvent.ModifierFlags = [.command, .option, .control, .shift]
        return (keyCode == 36 || keyCode == 76)
            && modifierFlags.intersection(.deviceIndependentFlagsMask).isDisjoint(with: blocking)
    }

    /// The item Return acts on: the selected row's item when exactly one
    /// row is selected.
    func itemForReturnKey() -> Any? {
        guard numberOfSelectedRows == 1, selectedRow >= 0 else { return nil }
        return item(atRow: selectedRow)
    }

    override func keyDown(with event: NSEvent) {
        if Self.isPlainReturn(keyCode: event.keyCode, modifierFlags: event.modifierFlags),
            let item = itemForReturnKey(),
            returnKeyHandler?(item) == true
        {
            return
        }
        super.keyDown(with: event)
    }

    // MARK: Releasing focus on outside clicks (local edit, see VENDORED.md)

    /// While set and in a window, a left click anywhere outside the outline
    /// takes keyboard focus away from it, so "focused" matches "what the
    /// user last clicked" even when the click lands on a view that doesn't
    /// take focus itself (a button, a plain label).
    var resignsFocusOnOutsideClick = false {
        didSet {
            guard resignsFocusOnOutsideClick != oldValue else { return }
            updateMouseDownMonitor()
        }
    }

    private var mouseDownMonitor: Any?

    private func updateMouseDownMonitor() {
        if let mouseDownMonitor {
            NSEvent.removeMonitor(mouseDownMonitor)
            self.mouseDownMonitor = nil
        }
        guard resignsFocusOnOutsideClick, window != nil else { return }
        mouseDownMonitor = NSEvent.addLocalMonitorForEvents(matching: .leftMouseDown) {
            [weak self] event in
            self?.handleMonitoredMouseDown(event) ?? event
        }
    }

    /// The monitor's body. Runs before AppKit dispatches the click, so a
    /// click that lands on a text field still focuses it normally; the
    /// event always passes through unchanged.
    func handleMonitoredMouseDown(_ event: NSEvent) -> NSEvent? {
        if let window, event.windowNumber == window.windowNumber {
            resignFocusIfOutside(clickInWindow: event.locationInWindow)
        }
        return event
    }

    /// Clears the window's first responder when the outline holds it and
    /// `point` (window coordinates) falls outside the outline's scroll view.
    func resignFocusIfOutside(clickInWindow point: NSPoint) {
        guard let window, window.firstResponder === self else { return }
        let container: NSView = enclosingScrollView ?? self
        guard !container.bounds.contains(container.convert(point, from: nil)) else { return }
        window.makeFirstResponder(nil)
    }

    @objc private func handleClick(_ sender: Any?) {
        guard togglesUnselectableRowsOnClick,
            clickedRow >= 0,
            let item = item(atRow: clickedRow),
            delegate?.outlineView?(self, shouldSelectItem: item) == false,
            isExpandable(item)
        else { return }
        if isItemExpanded(item) {
            animator().collapseItem(item)
        } else {
            animator().expandItem(item)
        }
    }

    // MARK: Hover tracking

    /// Hover state is tracked here, not per row: row-owned tracking areas
    /// miss the exit event when rows scroll or move under a stationary
    /// pointer, stranding rows in the hovered look. Every update marks the
    /// single row under the pointer and clears all others, so stale
    /// highlights cannot survive.
    var hoverHighlightEnabled = false {
        didSet {
            guard hoverHighlightEnabled != oldValue else { return }
            updateTrackingAreas()
            if !hoverHighlightEnabled { updateHover(to: nil) }
        }
    }

    private var scrollObserver: NSObjectProtocol?

    deinit {
        if let scrollObserver {
            NotificationCenter.default.removeObserver(scrollObserver)
        }
        if let mouseDownMonitor {
            NSEvent.removeMonitor(mouseDownMonitor)
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.filter { $0.owner === self }.forEach(removeTrackingArea)
        guard hoverHighlightEnabled else { return }
        addTrackingArea(
            NSTrackingArea(
                rect: .zero,
                options: [.mouseMoved, .mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect],
                owner: self))
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // Local edit (see VENDORED.md): the outside-click monitor lives
        // exactly as long as the outline is in a window.
        updateMouseDownMonitor()
        if let scrollObserver {
            NotificationCenter.default.removeObserver(scrollObserver)
            self.scrollObserver = nil
        }
        guard window != nil, let clipView = enclosingScrollView?.contentView else { return }
        clipView.postsBoundsChangedNotifications = true
        scrollObserver = NotificationCenter.default.addObserver(
            forName: NSView.boundsDidChangeNotification,
            object: clipView,
            queue: .main
        ) { [weak self] _ in
            self?.refreshHoverUnderPointer()
        }
    }

    override func mouseEntered(with event: NSEvent) {
        super.mouseEntered(with: event)
        updateHover(to: convert(event.locationInWindow, from: nil))
    }

    override func mouseMoved(with event: NSEvent) {
        super.mouseMoved(with: event)
        updateHover(to: convert(event.locationInWindow, from: nil))
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        updateHover(to: nil)
    }

    /// Re-derives the hovered row from the current pointer position; used
    /// when rows move without the mouse moving (scrolling).
    private func refreshHoverUnderPointer() {
        guard hoverHighlightEnabled, let window else { return }
        let point = convert(window.convertPoint(fromScreen: NSEvent.mouseLocation), from: nil)
        updateHover(to: visibleRect.contains(point) ? point : nil)
    }

    private func updateHover(to point: NSPoint?) {
        let target = point.map { row(at: $0) } ?? -1
        enumerateAvailableRowViews { rowView, row in
            (rowView as? HoverHighlightRowView)?.isHovered = row == target
        }
    }
}

@available(macOS 10.15, *)
extension OutlineViewController {
    func setContextMenuProvider(_ provider: ((Data.Element?) -> NSMenu?)?) {
        guard let menuOutlineView = outlineView as? MenuOutlineView else { return }
        guard let provider else {
            menuOutlineView.menuProvider = nil
            return
        }
        menuOutlineView.menuProvider = { anyItem in
            provider((anyItem as? OutlineViewItem<Data>)?.value)
        }
    }

    // Local edit (see VENDORED.md): Return-key action.
    func setReturnKeyAction(_ action: ((Data.Element) -> Bool)?) {
        guard let action else {
            outlineView.returnKeyHandler = nil
            return
        }
        outlineView.returnKeyHandler = { anyItem in
            guard let item = anyItem as? OutlineViewItem<Data> else { return false }
            return action(item.value)
        }
    }

    // Local edit (see VENDORED.md): release focus on outside clicks.
    func setResignsFocusOnOutsideClick(_ enabled: Bool) {
        outlineView.resignsFocusOnOutsideClick = enabled
    }
}

@available(macOS 10.15, *)
public extension OutlineView {
    /// Sets a provider for per-row context menus. The provider receives the
    /// clicked element, or `nil` for a click in the empty area of the view.
    func contextMenu(_ provider: @escaping (Data.Element?) -> NSMenu?) -> Self {
        var mutableSelf = self
        mutableSelf.contextMenuProvider = provider
        return mutableSelf
    }

    /// Paints a rounded `color` fill (radius `cornerRadius`) under the
    /// row the pointer is over. Selected rows keep their selection fill
    /// and never show the hover fill.
    func hoverHighlight(color: NSColor, cornerRadius: CGFloat) -> Self {
        var mutableSelf = self
        mutableSelf.hoverHighlight = (color, cornerRadius)
        return mutableSelf
    }

    /// Restricts selection to elements passing `predicate`. A click on a
    /// row that fails the predicate toggles its expansion (when it has
    /// children) instead of selecting it; keyboard selection skips it.
    func selectableRows(_ predicate: @escaping (Data.Element) -> Bool) -> Self {
        var mutableSelf = self
        mutableSelf.selectionFilter = predicate
        return mutableSelf
    }

    /// Draws row selection un-emphasized (the system's adaptive gray,
    /// `unemphasizedSelectedContentBackgroundColor`) instead of the accent
    /// color, in both light and dark appearance.
    func quietRowSelection() -> Self {
        var mutableSelf = self
        mutableSelf.quietRowSelectionEnabled = true
        return mutableSelf
    }

    /// Runs `action` with the selected element when the outline has
    /// keyboard focus and the user presses Return or keypad Enter (no
    /// Command/Option/Control/Shift). Return `true` when handled; `false`
    /// lets AppKit handle the key (which beeps).
    func onReturnKey(_ action: @escaping (Data.Element) -> Bool) -> Self {
        var mutableSelf = self
        mutableSelf.returnKeyAction = action
        return mutableSelf
    }

    /// A left click outside the outline takes keyboard focus away from it,
    /// even when the clicked view doesn't take focus itself.
    func resignsFocusOnOutsideClick() -> Self {
        var mutableSelf = self
        mutableSelf.resignsFocusOnOutsideClickEnabled = true
        return mutableSelf
    }
}

/// Row view that paints a soft rounded fill when `isHovered` is set by
/// the owning `MenuOutlineView` (which does all the pointer tracking).
/// Selection (drawn by the superclass) wins: the hover fill is skipped
/// on selected rows.
@available(macOS 11.0, *)
class HoverHighlightRowView: AdjustableSeparatorRowView {
    var hoverStyle: (color: NSColor, radius: CGFloat)?

    var isHovered = false {
        didSet {
            if isHovered != oldValue { needsDisplay = true }
        }
    }

    /// The system's source-list selection draws inset 10 pt from each row
    /// edge (measured off a live selected row on macOS 26); the hover fill
    /// mirrors that so both highlights share one shape.
    private static let sourceListSelectionInset: CGFloat = 10

    override func drawBackground(in dirtyRect: NSRect) {
        super.drawBackground(in: dirtyRect)
        guard isHovered, !isSelected, let hoverStyle else { return }
        hoverStyle.color.setFill()
        NSBezierPath(
            roundedRect: bounds.insetBy(dx: Self.sourceListSelectionInset, dy: 0),
            xRadius: hoverStyle.radius,
            yRadius: hoverStyle.radius
        ).fill()
    }
}

/// Row view whose selection always draws in the unemphasized (gray) style,
/// regardless of first-responder status.
@available(macOS 11.0, *)
final class QuietSelectionRowView: HoverHighlightRowView {
    override var isEmphasized: Bool {
        get { false }
        set {}
    }
}

@available(macOS 10.15, *)
extension OutlineViewController {
    func setQuietRowSelection(_ enabled: Bool) {
        delegate.quietRowSelection = enabled
    }

    func setSelectionFilter(_ filter: ((Data.Element) -> Bool)?) {
        delegate.selectionFilter = filter
        outlineView.togglesUnselectableRowsOnClick = filter != nil
    }

    func setHoverHighlight(_ style: (color: NSColor, radius: CGFloat)?) {
        delegate.hoverHighlight = style
        outlineView.hoverHighlightEnabled = style != nil
    }
}
