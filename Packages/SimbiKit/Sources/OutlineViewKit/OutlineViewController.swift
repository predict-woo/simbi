import Cocoa

@available(macOS 10.15, *)
public class OutlineViewController<Data: Sequence, Drop: DropReceiver>: NSViewController
where Drop.DataElement == Data.Element {
    // Local edit (see VENDORED.md): MenuOutlineView adds context-menu support.
    let outlineView = MenuOutlineView()
    let scrollView = NSScrollView(frame: NSRect(x: 0, y: 0, width: 400, height: 400))

    let dataSource: OutlineViewDataSource<Data, Drop>
    let delegate: OutlineViewDelegate<Data>
    let updater = OutlineViewUpdater<Data>()

    let childrenSource: ChildSource<Data>

    init(
        data: Data,
        childrenSource: ChildSource<Data>,
        content: @escaping (Data.Element) -> NSView,
        selectionChanged: @escaping (Data.Element?) -> Void,
        separatorInsets: ((Data.Element) -> NSEdgeInsets)?
    ) {
        scrollView.documentView = outlineView
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalRuler = true
        scrollView.drawsBackground = false

        outlineView.autoresizesOutlineColumn = false
        outlineView.headerView = nil
        outlineView.usesAutomaticRowHeights = true
        outlineView.columnAutoresizingStyle = .uniformColumnAutoresizingStyle

        let onlyColumn = NSTableColumn()
        onlyColumn.resizingMask = .autoresizingMask
        outlineView.addTableColumn(onlyColumn)

        dataSource = OutlineViewDataSource(
            items: data.map { OutlineViewItem(value: $0, children: childrenSource) },
            childSource: childrenSource
        )
        delegate = OutlineViewDelegate(
            content: content,
            selectionChanged: selectionChanged,
            separatorInsets: separatorInsets)
        outlineView.dataSource = dataSource
        outlineView.delegate = delegate

        self.childrenSource = childrenSource

        super.init(nibName: nil, bundle: nil)

        view.addSubview(scrollView)
        scrollView.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            scrollView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            scrollView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            scrollView.topAnchor.constraint(equalTo: view.topAnchor),
            scrollView.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
    }

    required init?(coder: NSCoder) {
        return nil
    }

    public override func loadView() {
        view = NSView()
    }

    public override func viewWillAppear() {
        // Size the column to take the full width. This combined with
        // the uniform column autoresizing style allows the column to
        // adjust its width with a change in width of the outline view.
        outlineView.sizeLastColumnToFit()
        super.viewWillAppear()
    }
}

// MARK: - Performing updates
@available(macOS 10.15, *)
extension OutlineViewController {
    func updateData(newValue: Data) {
        let newState = newValue.map { OutlineViewItem(value: $0, children: childrenSource) }

        outlineView.beginUpdates()

        dataSource.items = newState
        updater.performUpdates(
            outlineView: outlineView,
            oldStateTree: dataSource.treeMap,
            newState: newState,
            parent: nil)

        outlineView.endUpdates()

        // After updates, dataSource must rebuild its idTree for future updates
        dataSource.rebuildIDTree(rootItems: newState, outlineView: outlineView)
    }

    // Local edit (see VENDORED.md): the highlight always reflects the bound
    // element. Upstream latched `selectedItem` before trying to select and
    // early-returned on the same id afterwards, so a row that didn't exist
    // yet (inside a collapsed folder, or not inserted yet) was never
    // highlighted. Now a *new* selection (judged against `lastRevealedID`,
    // which a momentary nil doesn't clear) reveals its collapsed ancestors,
    // gets selected, and scrolls into view. A repeat only lights its row when
    // nothing is selected (the row appeared late, or an empty-area click
    // cleared it): never re-expanding a folder the user collapsed, never
    // undoing the user's scrolling, never overriding a row the user is
    // mid-click on (mouse-down highlights it; the change reports on mouse-up).
    func changeSelectedItem(to item: Data.Element?) {
        let target = item.map { OutlineViewItem(value: $0, children: childrenSource) }
        delegate.isApplyingSelection = true
        defer { delegate.isApplyingSelection = false }
        delegate.selectedItem = target

        guard let target else {
            outlineView.deselectAll(nil)
            return
        }
        let isNewTarget = delegate.lastRevealedID != target.id
        delegate.lastRevealedID = target.id
        if isNewTarget {
            for ancestor in ancestors(of: target.id) where !outlineView.isItemExpanded(ancestor) {
                outlineView.expandItem(ancestor)
            }
        }
        let row = outlineView.row(forItem: target)
        guard row != -1 else {
            outlineView.deselectAll(nil)
            return
        }
        let rowNeedsSelecting =
            isNewTarget
            ? outlineView.selectedRowIndexes != IndexSet([row])
            : outlineView.selectedRow == -1
        if rowNeedsSelecting {
            outlineView.selectRowIndexes(IndexSet([row]), byExtendingSelection: false)
        }
        if isNewTarget {
            outlineView.scrollRowToVisible(row)
        }
    }

    /// Root-first chain of the items containing `id`, excluding the item
    /// itself; empty when it sits at the root or isn't in the tree.
    private func ancestors(of id: Data.Element.ID) -> [OutlineViewItem<Data>] {
        func path(in items: [OutlineViewItem<Data>]) -> [OutlineViewItem<Data>]? {
            for item in items {
                if item.id == id { return [] }
                if let children = item.children, let below = path(in: children) {
                    return [item] + below
                }
            }
            return nil
        }
        return path(in: dataSource.items) ?? []
    }

    @available(macOS 11.0, *)
    func setStyle(to style: NSOutlineView.Style) {
        outlineView.style = style
    }

    func setIndentation(to width: CGFloat) {
        outlineView.indentationPerLevel = width
    }

    func setRowSeparator(visibility: SeparatorVisibility) {
        switch visibility {
        case .hidden:
            outlineView.gridStyleMask = []
        case .visible:
            outlineView.gridStyleMask = .solidHorizontalGridLineMask
        }
    }

    func setRowSeparator(color: NSColor) {
        guard color != outlineView.gridColor else {
            return
        }

        outlineView.gridColor = color
        outlineView.reloadData()
    }

    func setDragSourceWriter(_ writer: DragSourceWriter<Data.Element>?) {
        dataSource.dragWriter = writer
    }

    func setDropReceiver(_ receiver: Drop?) {
        dataSource.dropReceiver = receiver
    }

    func setAcceptedDragTypes(_ acceptedTypes: [NSPasteboard.PasteboardType]?) {
        outlineView.unregisterDraggedTypes()
        if let acceptedTypes,
            !acceptedTypes.isEmpty
        {
            outlineView.registerForDraggedTypes(acceptedTypes)
        }
    }
}
