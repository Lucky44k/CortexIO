import QtQuick
import QtQuick.Controls
import QtQuick.Controls.impl
import QtQuick.Layouts
import QtQuick.Dialogs
import CortexIO 1.0

ApplicationWindow {
    id: window
    width: 1160
    height: 740
    minimumWidth: 720
    minimumHeight: 420
    visible: true
    title: browser.tabs[browser.currentTab] ? browser.tabs[browser.currentTab] + " — CortexIO" : "CortexIO"

    Browser {
        id: browser
        Component.onCompleted: action("init", "")
    }

    readonly property var preferences: parse(browser.settings, {})
    onPreferencesChanged: Qt.uiLanguage = preferences.language || "en"
    readonly property var capabilities: parse(browser.capabilities, {})
    readonly property var places: parse(browser.places, [])
    readonly property var plugins: parse(browser.plugins, [])
    SystemPalette { id: system }
    readonly property bool systemDark: Qt.styleHints.colorScheme === Qt.ColorScheme.Dark
        || system.window.hslLightness < 0.5
    readonly property bool dark: preferences.theme === "dark" || (preferences.theme !== "light" && systemDark)
    // The system palette is used unless an explicit theme contradicts it; then Breeze colors apply.
    readonly property bool followSystem: dark === systemDark
    readonly property color canvas: followSystem
        ? (dark ? Qt.darker(system.base, 1.1) : system.base)
        : (dark ? "#121417" : "#ffffff")
    readonly property color chrome: followSystem
        ? (dark ? Qt.lighter(system.window, 1.22) : Qt.darker(system.window, 1.04))
        : (dark ? "#25292e" : "#e6e8ea")
    readonly property color sidebar: chrome
    readonly property color ink: followSystem ? system.text : dark ? "#fcfcfc" : "#232629"
    // Nordic green, more saturated than Nord frost #8fbcbb; a deeper shade for light backgrounds.
    readonly property color accent: dark ? "#5ec9bb" : "#389488"
    readonly property color line: Qt.alpha(ink, dark ? 0.16 : 0.13)
    readonly property color muted: Qt.alpha(ink, 0.62)
    readonly property color selected: Qt.alpha(accent, dark ? 0.38 : 0.26)
    readonly property color hover: Qt.alpha(accent, dark ? 0.16 : 0.11)
    readonly property color danger: dark ? "#ff8a80" : "#c0392b"
    readonly property bool grid: preferences.grid === true
    readonly property bool showExtensions: preferences.extensions !== false
    readonly property bool animations: preferences.animations !== false
    readonly property int iconSize: Math.min(96, Math.max(24, Number(preferences.iconSize) || 48))
    readonly property var breadcrumbs: addressParts(browser.address)
    readonly property bool blockingDialogOpen: form.visible || connection.visible || archiveForm.visible || properties.visible
        || removal.visible || forgetConnection.visible || extensions.visible || contextMenuConfig.visible
        || permissionsDialog.visible || uploadPicker.visible || destinationPicker.visible || archivePassword.visible
    readonly property var contextItems: [
        {id: "open", label: qsTr("Open")},
        {id: "open-with", label: qsTr("Open with…")},
        {id: "terminal", label: qsTr("Open location in terminal")},
        {id: "rename", label: qsTr("Rename…")},
        {id: "copy", label: qsTr("Copy")},
        {id: "copy-path", label: qsTr("Copy path")},
        {id: "cut", label: qsTr("Cut")},
        {id: "paste", label: qsTr("Paste")},
        {id: "mkdir", label: qsTr("New folder…")},
        {id: "trash", label: qsTr("Move to Trash…")},
        {id: "delete", label: qsTr("Delete permanently…")},
        {id: "archive", label: qsTr("Archive")},
        {id: "permissions", label: qsTr("Permissions…")},
        {id: "properties", label: qsTr("Properties")}
    ]
    function contextVisible(id) {
        return !(preferences.hiddenContextActions || []).includes(id)
    }
    readonly property bool editing: addressField.activeFocus || searchField.activeFocus || blockingDialogOpen
    readonly property bool hasSelection: browser.selectionCount > 0
    property int hoveredRow: -1
    readonly property var archivePattern: /\.(zip|7z|tar|tar\.gz|tgz|tar\.xz|txz|tar\.zst|tzst)$/i
    readonly property bool archiveSelected: hasSelection
        && archivePattern.test(views.item?.currentItem?.entryName ?? "")
    // Set while an extraction started here may ask for a password.
    property bool pendingArchive: false
    property bool closePending: false

    onClosing: event => {
        if (browser.operationActive) {
            event.accepted = false
            if (!closePending) {
                closePending = true
                browser.action("cancel", "")
            }
        }
    }

    onBlockingDialogOpenChanged: if (blockingDialogOpen) operationDialog.close()

    color: chrome
    palette.window: chrome
    palette.windowText: ink
    palette.base: canvas
    palette.alternateBase: sidebar
    palette.text: ink
    palette.button: chrome
    palette.buttonText: ink
    palette.highlight: accent
    palette.highlightedText: dark ? "#2e3440" : "#ffffff"
    palette.placeholderText: muted
    palette.link: accent

    function parse(value, fallback) {
        try {
            return JSON.parse(value)
        } catch (error) {
            return fallback
        }
    }

    function addressParts(address) {
        if (!address)
            return []
        const protocol = address.indexOf(":/")
        const archiveEnd = address.startsWith("archive:") ? address.lastIndexOf("!/") : -1
        const host = address.indexOf("://")
        const rootEnd = archiveEnd >= 0 ? archiveEnd + 2
            : host >= 0 ? address.indexOf("/", host + 3) + 1
            : protocol >= 0 ? protocol + 2
            : address.startsWith("/") ? 1 : 0
        if (!rootEnd)
            return [{label: address, address: address}]
        const root = address.slice(0, rootEnd)
        // Archive addresses are URL-encoded; only their labels are decoded.
        const label = text => {
            if (archiveEnd < 0)
                return text
            try { return decodeURIComponent(text) } catch (error) { return text }
        }
        const rootLabel = archiveEnd >= 0 ? label(root.slice(root.lastIndexOf("/", archiveEnd) + 1, archiveEnd))
            : root === "network:/" ? qsTr("Network") : root === "trash:/" ? qsTr("Trash")
            : root === "/" ? "/" : root.slice(0, -1)
        const result = [{
            label: rootLabel,
            address: root
        }]
        let path = root
        for (const segment of address.slice(rootEnd).split("/")) {
            if (segment) {
                path += (path.endsWith("/") ? "" : "/") + segment
                result.push({label: label(segment), address: path})
            }
        }
        return result
    }

    function placesIn(group) {
        return places.filter(place => {
            if (place.group)
                return place.group.toLowerCase() === group.toLowerCase()
            if (/^(computer|trash|file):|^\/(media|mnt|run\/media)(\/|$)/.test(place.address))
                return group === "Devices"
            if (/^[a-z]+:/.test(place.address))
                return group === "Network"
            if (["Home", "Desktop", "Documents", "Downloads", "Music",
                 "Pictures", "Videos"].includes(place.label))
                return group === "Places"
            return group === "Favorites"
        })
    }

    function go(address) {
        if (address && address.trim()) {
            browser.action(address.startsWith("mount:") ? "mount" : "go", address)
            files.forceActiveFocus()
        }
    }

    function editAddress() {
        addressField.editingPath = true
        addressField.text = browser.address
        addressField.forceActiveFocus()
        addressField.selectAll()
    }

    function ask(name, heading, label, initial) {
        form.command = name
        form.title = heading
        formLabel.text = label
        formField.text = initial || ""
        form.open()
    }

    function archiveAction(command, path) {
        pendingArchive = true
        browser.action(command, path)
    }

    function confirmRemoval(command) {
        removal.command = command
        removal.open()
    }

    function showProperties() {
        browser.action("properties", "")
        properties.open()
    }

    function dragPayload(urls, target, move) {
        return JSON.stringify({urls: Array.from(urls, String), target: target, move: move})
    }

    Connections {
        target: browser
        function onOperationActiveChanged() {
            if (!browser.operationActive) {
                Qt.callLater(() => {
                    if (!archivePassword.visible && !browser.error.startsWith("Password:"))
                        window.pendingArchive = false
                })
                operationDialog.close()
                operationDialog.hiddenForOperation = false
                if (window.closePending)
                    Qt.callLater(window.close)
            }
        }
        function onErrorChanged() {
            if (browser.error.startsWith("Password:") && window.pendingArchive)
                archivePassword.open()
        }
        function onAddressChanged() {
            addressField.editingPath = false
            searchField.clear()
            window.hoveredRow = -1
            if (views.item) {
                views.item.currentIndex = -1
                views.item.positionViewAtBeginning()
            }
        }
    }

    component Tool: Button {
        id: tool
        flat: true
        focusPolicy: Qt.TabFocus
        spacing: 6
        implicitHeight: 30
        implicitWidth: implicitContentWidth + leftPadding + rightPadding
        leftPadding: 7
        rightPadding: 7
        icon.width: 16
        icon.height: 16
        icon.color: window.ink
        opacity: enabled ? 1 : 0.4
        Accessible.name: text
        contentItem: IconLabel {
            spacing: tool.spacing
            display: tool.display
            icon: tool.icon
            text: tool.text
            font: tool.font
            color: window.ink
        }
        background: Rectangle {
            radius: 6
            color: tool.down || tool.checked ? window.selected
                : tool.hovered || tool.visualFocus ? window.hover : "transparent"
            Behavior on color { enabled: window.animations; ColorAnimation { duration: 110 } }
        }
        ToolTip.visible: hovered && display === AbstractButton.IconOnly
        ToolTip.text: text
        ToolTip.delay: 750
    }

    component Divider: Rectangle {
        color: window.line
        implicitWidth: 1
        implicitHeight: 1
    }

    component LabelText: Label {
        color: window.ink
        elide: Text.ElideRight
        textFormat: Text.PlainText
    }

    component SortHeader: Tool {
        id: sortHeader
        required property string column
        property string caption
        readonly property bool active: window.preferences.sort === column
        text: caption
        implicitHeight: 28
        leftPadding: 8
        onClicked: browser.action(active ? "descending" : "sort", active ? "" : column)
        background: Rectangle {
            color: sortHeader.hovered ? window.hover : "transparent"
            Divider { anchors.right: parent.right; height: parent.height; color: Qt.alpha(window.ink, 0.08) }
        }
        contentItem: RowLayout {
            LabelText {
                Layout.fillWidth: true
                text: sortHeader.caption
                color: window.muted
            }
            LabelText {
                visible: sortHeader.active
                text: window.preferences.descending ? "▾" : "▴"
                color: window.muted
            }
        }
    }

    component MenuTool: Tool {
        id: menuTool
        required property Menu menu
        onClicked: menu.popup(menuTool, 0, menuTool.height)
        contentItem: RowLayout {
            spacing: 6
            IconLabel {
                icon: menuTool.icon
                text: menuTool.text
                font: menuTool.font
                color: window.ink
                spacing: menuTool.spacing
            }
            IconLabel {
                icon.name: "arrow-down"
                icon.width: 10
                icon.height: 10
                icon.color: window.muted
            }
        }
    }

    header: ColumnLayout {
        spacing: 0

        // Tab strip
        Rectangle {
            id: tabStrip
            color: window.dark ? Qt.darker(window.chrome, 1.25) : Qt.darker(window.chrome, 1.06)
            Layout.fillWidth: true
            Layout.preferredHeight: 38

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 6
                anchors.rightMargin: 4
                spacing: 2

                Flickable {
                    id: tabsArea
                    Layout.fillHeight: true
                    Layout.preferredWidth: Math.min(tabs.width, tabStrip.width - 50)
                    contentWidth: tabs.width
                    contentHeight: height
                    boundsBehavior: Flickable.StopAtBounds
                    clip: true
                    flickableDirection: Flickable.HorizontalFlick

                    Row {
                        id: tabs
                        height: parent.height
                        spacing: 1
                        Repeater {
                            model: browser.tabs
                            delegate: Rectangle {
                                id: tab
                                required property int index
                                required property string modelData
                                readonly property bool current: index === browser.currentTab
                                width: Math.max(120, Math.min(210, (tabStrip.width - 50) / browser.tabs.length - 4))
                                height: 30
                                y: 4
                                radius: 6
                                color: current ? window.chrome : tabHover.hovered ? Qt.alpha(window.ink, 0.06) : "transparent"

                                HoverHandler { id: tabHover }
                                RowLayout {
                                    anchors.fill: parent
                                    anchors.leftMargin: 2
                                    anchors.rightMargin: 3
                                    spacing: 0
                                    Tool {
                                        readonly property string tabIcon: browser.tabIcons[tab.index] || "folder"
                                        Layout.fillWidth: true
                                        text: tab.modelData
                                        icon.name: tabIcon === "folder" ? "" : tabIcon
                                        icon.source: tabIcon === "folder"
                                            ? "qrc:/qt/qml/CortexIO/icons/folder-" + (window.dark ? "dark" : "light") + ".svg"
                                            : ""
                                        icon.color: "transparent"
                                        font.weight: tab.current ? Font.DemiBold : Font.Normal
                                        background: null
                                        onClicked: browser.action("switch-tab", String(tab.index))
                                        contentItem: IconLabel {
                                            icon: parent.icon
                                            text: parent.text
                                            font: parent.font
                                            color: window.ink
                                            spacing: 7
                                            alignment: Qt.AlignLeft | Qt.AlignVCenter
                                        }
                                        ToolTip.visible: hovered
                                    }
                                    Tool {
                                        text: qsTr("Close tab")
                                        icon.name: "window-close"
                                        icon.width: 14
                                        icon.height: 14
                                        display: AbstractButton.IconOnly
                                        implicitHeight: 24
                                        implicitWidth: 24
                                        visible: browser.tabs.length > 1
                                        onClicked: browser.action("close-tab", String(tab.index))
                                    }
                                }

                                onCurrentChanged: {
                                    if (current)
                                        tabsArea.contentX = Math.max(0, Math.min(x, tabsArea.contentWidth - tabsArea.width))
                                }
                            }
                        }
                    }
                }

                Tool {
                    text: qsTr("New tab (Ctrl+T)")
                    icon.name: "list-add"
                    display: AbstractButton.IconOnly
                    onClicked: browser.action("new-tab", "")
                }
                Item { Layout.fillWidth: true }
            }
        }

        // Unified toolbar
        Rectangle {
            color: window.chrome
            Layout.fillWidth: true
            Layout.preferredHeight: 48

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 8
                anchors.rightMargin: 10
                spacing: 3
                Tool {
                    text: qsTr("Back (Alt+Left)")
                    icon.name: "go-previous"
                    display: AbstractButton.IconOnly
                    enabled: window.capabilities.back === true
                    onClicked: browser.action("back", "")
                }
                Tool {
                    text: qsTr("Forward (Alt+Right)")
                    icon.name: "go-next"
                    display: AbstractButton.IconOnly
                    enabled: window.capabilities.forward === true
                    onClicked: browser.action("forward", "")
                }
                Tool {
                    text: qsTr("Up (Alt+Up)")
                    icon.name: "go-up"
                    display: AbstractButton.IconOnly
                    enabled: window.capabilities.up === true
                    onClicked: browser.action("up", "")
                }
                Tool {
                    text: qsTr("Refresh (F5)")
                    icon.name: "view-refresh"
                    display: AbstractButton.IconOnly
                    onClicked: browser.action("refresh", "")
                }
                Divider { Layout.preferredHeight: 20; Layout.leftMargin: 4; Layout.rightMargin: 4 }
                MenuTool {
                    text: qsTr("New")
                    icon.name: "list-add"
                    menu: newMenu
                    enabled: !!(window.capabilities.mkdir || window.capabilities.local)
                }
                Tool {
                    text: qsTr("Paste (Ctrl+V)")
                    icon.name: "edit-paste"
                    display: AbstractButton.IconOnly
                    enabled: !!(window.capabilities.local || window.capabilities.remote)
                    onClicked: browser.action("paste", "")
                }
                Tool {
                    text: qsTr("Empty Trash")
                    icon.name: "trash-empty"
                    visible: !!window.capabilities.trash
                    enabled: (views.item?.count ?? 0) > 0
                    onClicked: window.confirmRemoval("empty-trash")
                }
                Rectangle {
                    id: addressBox
                    Layout.fillWidth: true
                    Layout.preferredHeight: 32
                    Layout.leftMargin: 6
                    color: window.canvas
                    border.color: addressField.activeFocus ? window.accent : window.line
                    radius: 6

                    RowLayout {
                        anchors.fill: parent
                        anchors.margins: 1
                        spacing: 0
                        Tool {
                            readonly property string currentIcon: browser.tabIcons[browser.currentTab]
                                || (window.capabilities.local ? "folder" : "network-server")
                            text: qsTr("Edit location (Ctrl+L)")
                            icon.name: currentIcon === "folder" ? "" : currentIcon
                            icon.source: currentIcon === "folder"
                                ? "qrc:/qt/qml/CortexIO/icons/folder-" + (window.dark ? "dark" : "light") + ".svg"
                                : ""
                            icon.color: "transparent"
                            display: AbstractButton.IconOnly
                            implicitHeight: 28
                            background: null
                            onClicked: window.editAddress()
                        }
                        Flickable {
                            id: pathView
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            visible: !addressField.editingPath
                            contentWidth: path.width
                            contentHeight: height
                            clip: true
                            boundsBehavior: Flickable.StopAtBounds
                            flickableDirection: Flickable.HorizontalFlick
                            onContentWidthChanged: contentX = Math.max(0, contentWidth - width)
                            onWidthChanged: contentX = Math.max(0, contentWidth - width)

                            Row {
                                id: path
                                height: parent.height
                                Repeater {
                                    model: window.breadcrumbs
                                    delegate: Row {
                                        required property var modelData
                                        required property int index
                                        height: parent.height
                                        LabelText {
                                            text: "›"
                                            color: window.muted
                                            visible: index !== 0
                                            height: parent.height
                                            leftPadding: 1
                                            rightPadding: 1
                                            verticalAlignment: Text.AlignVCenter
                                        }
                                        Tool {
                                            text: modelData.group === "Places" || modelData.address === "network:/"
                                        ? qsTranslate("Places", modelData.label) : modelData.label
                                            implicitHeight: 26
                                            anchors.verticalCenter: parent.verticalCenter
                                            leftPadding: 5
                                            rightPadding: 5
                                            onClicked: window.go(modelData.address)
                                        }
                                    }
                                }
                            }
                            TapHandler {
                                onTapped: point => {
                                    if (point.position.x + pathView.contentX >= path.width)
                                        window.editAddress()
                                }
                            }
                        }
                        TextField {
                            id: addressField
                            property bool editingPath: false
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            visible: editingPath
                            Accessible.name: qsTr("Location")
                            background: null
                            color: window.ink
                            selectByMouse: true
                            onAccepted: {
                                window.go(text)
                                editingPath = false
                            }
                            onActiveFocusChanged: if (!activeFocus) editingPath = false
                            Keys.onEscapePressed: {
                                editingPath = false
                                files.forceActiveFocus()
                            }
                        }
                        Tool {
                            text: qsTr("Bookmark location")
                            icon.name: "bookmark-new"
                            display: AbstractButton.IconOnly
                            implicitHeight: 28
                            onClicked: browser.action("toggle-bookmark", "")
                        }
                    }
                }

                Rectangle {
                    Layout.preferredWidth: window.width < 850 ? 150 : 210
                    Layout.preferredHeight: 32
                    Layout.leftMargin: 6
                    color: window.canvas
                    border.color: searchField.activeFocus ? window.accent : window.line
                    radius: 8

                    RowLayout {
                        anchors.fill: parent
                        anchors.margins: 1
                        anchors.rightMargin: 6
                        spacing: 0
                        TextField {
                            id: searchField
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            placeholderText: window.breadcrumbs.length
                                ? qsTr("Search %1").arg(window.breadcrumbs[window.breadcrumbs.length - 1].label)
                                : qsTr("Search here")
                            placeholderTextColor: window.muted
                            color: window.ink
                            Accessible.name: qsTr("Search here")
                            background: null
                            leftPadding: 8
                            selectByMouse: true
                            onTextEdited: searchDelay.restart()
                            onAccepted: {
                                searchDelay.stop()
                                browser.action("search", text)
                                files.forceActiveFocus()
                            }
                            Keys.onEscapePressed: {
                                searchDelay.stop()
                                clear()
                                browser.action("search", "")
                                files.forceActiveFocus()
                            }
                            Timer {
                                id: searchDelay
                                interval: 180
                                onTriggered: browser.action("search", searchField.text)
                            }
                        }
                        IconLabel {
                            icon.name: "edit-find"
                            icon.width: 16
                            icon.height: 16
                            icon.color: window.muted
                            TapHandler { onTapped: searchField.forceActiveFocus() }
                        }
                    }
                }
                Divider { Layout.preferredHeight: 20; Layout.leftMargin: 4; Layout.rightMargin: 4 }
                MenuTool {
                    text: qsTr("Sort")
                    icon.name: "view-sort"
                    menu: sortMenu
                }
                MenuTool {
                    text: qsTr("View")
                    icon.name: window.grid ? "view-list-icons" : "view-list-details"
                    menu: viewMenu
                }
                Tool {
                    id: moreButton
                    text: qsTr("More actions")
                    icon.name: "overflow-menu"
                    display: AbstractButton.IconOnly
                    onClicked: actionsMenu.popup(moreButton, 0, height)
                }
                Tool {
                    id: settingsButton
                    text: qsTr("Settings")
                    icon.name: "settings-configure"
                    display: AbstractButton.IconOnly
                    onClicked: settingsMenu.popup(settingsButton, 0, settingsButton.height)
                }
            }
        }
    }

    RowLayout {
        anchors.fill: parent
        spacing: 0

        Rectangle {
            color: window.sidebar
            Layout.fillHeight: true
            Layout.preferredWidth: window.width < 850 ? 170 : 210

            ScrollView {
                anchors.fill: parent
                contentWidth: availableWidth
                clip: true

                Column {
                    width: parent.width
                    topPadding: 6
                    bottomPadding: 8
                    spacing: 6

                    Repeater {
                        model: ["Places", "Favorites", "Devices", "Network"]
                        delegate: Item {
                            required property string modelData
                            property var entries: window.placesIn(modelData)
                            readonly property bool pinTarget: modelData === "Places" || modelData === "Favorites"
                            width: parent.width
                            height: sectionCol.implicitHeight
                            visible: entries.length > 0 || modelData === "Network"

                            DropArea {
                                id: placeDrop
                                anchors.fill: parent
                                enabled: parent.pinTarget
                                onDropped: drop => {
                                    if (drop.hasUrls) {
                                        browser.action("add-favorite", JSON.stringify(drop.urls.map(String)))
                                        drop.acceptProposedAction()
                                    }
                                }
                            }
                            Column {
                                id: sectionCol
                                width: parent.width
                                leftPadding: 4
                                rightPadding: 4
                                Rectangle {
                                    visible: placeDrop.containsDrag
                                    width: parent.width - 8
                                    height: 2
                                    radius: 1
                                    color: window.accent
                                }

                            LabelText {
                                text: qsTranslate("Places", modelData).toLocaleUpperCase()
                                color: Qt.alpha(window.ink, 0.48)
                                x: 10
                                height: 24
                                verticalAlignment: Text.AlignVCenter
                                font.weight: Font.DemiBold
                                font.letterSpacing: 0.8
                                font.pointSize: Qt.application.font.pointSize > 2 ? Qt.application.font.pointSize - 2 : 7
                            }
                            Repeater {
                                model: entries
                                delegate: Tool {
                                    required property var modelData
                                    width: parent.width - 8
                                    text: modelData.label
                                    icon.name: modelData.icon
                                    icon.width: 20
                                    icon.height: 20
                                    icon.color: "transparent"
                                    checked: modelData.address === browser.address
                                    readonly property bool metered: modelData.usage !== undefined
                                    implicitHeight: metered ? 38 : 32
                                    bottomPadding: metered ? 10 : topPadding
                                    leftPadding: 12
                                    spacing: 10
                                    Rectangle {
                                        visible: parent.checked
                                        x: 3
                                        width: 3
                                        height: 16
                                        radius: 1.5
                                        anchors.verticalCenter: parent.verticalCenter
                                        color: window.accent
                                    }
                                    ToolTip.visible: hovered && !!modelData.detail
                                    ToolTip.text: modelData.detail || ""
                                    ToolTip.delay: 750
                                    // Fill level under the device name; red above 90 %.
                                    Rectangle {
                                        visible: parent.metered
                                        x: parent.leftPadding + parent.icon.width + parent.spacing
                                        width: parent.width - x - 10
                                        height: 3
                                        radius: 1.5
                                        anchors.bottom: parent.bottom
                                        anchors.bottomMargin: 5
                                        color: window.line
                                        Rectangle {
                                            width: parent.width * Math.min(1, modelData.usage || 0)
                                            height: parent.height
                                            radius: parent.radius
                                            color: modelData.usage > 0.9 ? window.danger : window.accent
                                        }
                                    }
                                    contentItem: IconLabel {
                                        icon: parent.icon
                                        text: parent.text
                                        font: parent.font
                                        color: window.ink
                                        spacing: parent.spacing
                                        alignment: Qt.AlignLeft | Qt.AlignVCenter
                                    }
                                    onClicked: window.go(modelData.address)
                                    TapHandler {
                                        acceptedButtons: Qt.RightButton
                                        onTapped: () => {
                                            placeMenu.place = modelData
                                            placeMenu.popup()
                                        }
                                    }
                                }
                            }
                            Tool {
                                visible: modelData === "Network"
                                text: qsTr("Add connection…")
                                icon.name: "list-add"
                                width: parent.width - 8
                                implicitHeight: 30
                                leftPadding: 11
                                spacing: 11
                                contentItem: IconLabel {
                                    icon: parent.icon
                                    text: parent.text
                                    font: parent.font
                                    color: window.muted
                                    spacing: parent.spacing
                                    alignment: Qt.AlignLeft | Qt.AlignVCenter
                                }
                                onClicked: connection.open()
                            }
                            }
                        }
                    }
                }
            }
        }

        Rectangle {
            Layout.fillHeight: true
            Layout.fillWidth: true
            Layout.rightMargin: 10
            Layout.bottomMargin: 4
            Layout.topMargin: 2
            radius: 10
            color: window.canvas
            border.color: window.line
            border.width: 1
            clip: true

            ColumnLayout {
                anchors.fill: parent
                anchors.margins: 1
                spacing: 0

            Rectangle {
                id: tableHeader
                Layout.fillWidth: true
                Layout.preferredHeight: 28
                visible: !window.grid
                color: window.canvas

                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 2
                    anchors.rightMargin: 13
                    spacing: 0

                    SortHeader { column: "name"; caption: qsTr("Name"); Layout.fillWidth: true }
                    SortHeader { column: "modified"; caption: qsTr("Date modified"); Layout.preferredWidth: files.dateWidth }
                    SortHeader { column: "kind"; caption: qsTr("Type"); Layout.preferredWidth: files.kindWidth }
                    SortHeader { column: "size"; caption: qsTr("Size"); Layout.preferredWidth: files.sizeWidth }
                }
            }
            Divider { Layout.fillWidth: true; visible: !window.grid; color: Qt.alpha(window.ink, 0.08) }

            FocusScope {
                id: files
                Layout.fillWidth: true
                Layout.fillHeight: true
                focus: true

                readonly property int kindWidth: width > 670 ? 140 : 100
                readonly property int sizeWidth: 96
                readonly property int dateWidth: width > 670 ? 166 : 136
                readonly property int rowHeight: 26
                readonly property int cellWidth: Math.max(104, window.iconSize + 50)
                readonly property int cellHeight: window.iconSize + 58

                function currentItemName() {
                    return views.item?.currentItem?.entryName || ""
                }

                function rowAt(x, y) {
                    const view = views.item
                    return view ? view.indexAt(x + view.contentX, y + view.contentY) : -1
                }

                function selectBox(x1, y1, x2, y2, extend) {
                    const view = views.item
                    if (!view?.count)
                        return
                    const columns = window.grid ? Math.max(1, Math.floor(view.width / cellWidth)) : 1
                    const height = window.grid ? cellHeight : rowHeight
                    const offset = view.contentY - view.originY
                    const top = Math.floor((Math.min(y1, y2) + offset) / height)
                    const bottom = Math.floor((Math.max(y1, y2) + offset) / height)
                    const left = window.grid ? Math.floor(Math.min(x1, x2) / cellWidth) : 0
                    const right = window.grid ? Math.min(columns - 1, Math.floor(Math.max(x1, x2) / cellWidth)) : 0
                    if (!extend)
                        browser.action("clear-selection", "")
                    for (let line = Math.max(0, top); line <= bottom; ++line) {
                        const first = line * columns + left
                        const last = Math.min(line * columns + right, view.count - 1)
                        if (first < view.count && last >= first)
                            browser.selectRange(first, last, true)
                    }
                }

                function moveCurrent(key, modifiers) {
                    const view = views.item
                    if (!view?.count)
                        return
                    const columns = window.grid ? Math.max(1, Math.floor(view.width / cellWidth)) : 1
                    const steps = Math.max(1, Math.floor(view.height / (window.grid ? cellHeight : rowHeight))) * columns
                    const distance = key === Qt.Key_PageUp ? -steps : key === Qt.Key_PageDown ? steps
                        : key === Qt.Key_Up ? -columns : key === Qt.Key_Down ? columns
                        : key === Qt.Key_Left ? -1 : 1
                    const index = key === Qt.Key_End ? view.count - 1
                        : key === Qt.Key_Home || view.currentIndex < 0 ? 0
                        : Math.max(0, Math.min(view.count - 1, view.currentIndex + distance))
                    view.currentIndex = index
                    view.positionViewAtIndex(index, window.grid ? GridView.Contain : ListView.Contain)
                    if (!(modifiers & Qt.ControlModifier))
                        browser.select(index, modifiers)
                }

                Keys.onPressed: event => {
                    const key = event.key
                    if ([Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down,
                         Qt.Key_Home, Qt.Key_End, Qt.Key_PageUp, Qt.Key_PageDown].includes(key)
                         && !(event.modifiers & Qt.AltModifier)) {
                        moveCurrent(key, event.modifiers)
                    } else if ((key === Qt.Key_Enter || key === Qt.Key_Return) && views.item?.currentIndex >= 0) {
                        browser.activate(views.item.currentIndex)
                    } else if (key === Qt.Key_Space && views.item?.currentIndex >= 0) {
                        browser.select(views.item.currentIndex, Qt.ControlModifier)
                    } else if (key === Qt.Key_Menu) {
                        actionsMenu.popup()
                    } else if (key === Qt.Key_Escape) {
                        browser.action("clear-selection", "")
                    } else {
                        return
                    }
                    event.accepted = true
                }

                Rectangle { anchors.fill: parent; color: window.canvas }

                Loader {
                    id: views
                    anchors.fill: parent
                    anchors.leftMargin: window.grid ? 8 : 0
                    anchors.rightMargin: 13
                    anchors.topMargin: window.grid ? 8 : 0
                    sourceComponent: window.grid ? gridView : listView
                }

                LabelText {
                    anchors.centerIn: parent
                    visible: !browser.busy && !views.item?.count
                    color: window.muted
                    text: searchField.text ? qsTr("No matching items") : qsTr("This location is empty")
                }

                MouseArea {
                    id: pointer
                    anchors.fill: views
                    acceptedButtons: Qt.LeftButton | Qt.RightButton
                    hoverEnabled: true

                    property real startX
                    property real startY
                    property int startRow: -1
                    property int pressModifiers
                    property bool banding
                    property bool dragging
                    property bool keepSelection

                    onExited: window.hoveredRow = -1
                    onPressed: mouse => {
                        files.forceActiveFocus()
                        startX = mouse.x
                        startY = mouse.y
                        startRow = mouse.button === Qt.LeftButton && (mouse.modifiers & Qt.AltModifier)
                            ? -1 : files.rowAt(mouse.x, mouse.y)
                        pressModifiers = mouse.modifiers
                        banding = false
                        dragging = false
                        if (startRow >= 0) {
                            views.item.currentIndex = startRow
                            keepSelection = views.item.currentItem?.entrySelected === true
                            if ((mouse.button === Qt.LeftButton && (!keepSelection || mouse.modifiers))
                                    || (mouse.button === Qt.RightButton && !keepSelection))
                                browser.select(startRow, mouse.modifiers)
                        }
                        if (mouse.button === Qt.RightButton) {
                            if (startRow < 0)
                                browser.action("clear-selection", "")
                            actionsMenu.popup()
                        }
                    }

                    onPositionChanged: mouse => {
                        window.hoveredRow = files.rowAt(mouse.x, mouse.y)
                        if (!(pressedButtons & Qt.LeftButton) || dragging
                                || Math.hypot(mouse.x - startX, mouse.y - startY) < 8)
                            return
                        if (startRow < 0) {
                            banding = true
                        } else {
                            const urls = Array.from(browser.dragUrls(), String)
                            if (urls.length) {
                                dragging = true
                                dragSource.payload = {"text/uri-list": urls.join("\r\n") + "\r\n"}
                                dragSource.Drag.active = true
                            }
                        }
                    }

                    onReleased: mouse => {
                        if (mouse.button !== Qt.LeftButton)
                            return
                        if (banding) {
                            files.selectBox(startX, startY, mouse.x, mouse.y,
                                            !!(pressModifiers & (Qt.ControlModifier | Qt.ShiftModifier)))
                        } else if (!dragging && startRow < 0 && !pressModifiers) {
                            browser.action("clear-selection", "")
                        } else if (!dragging && startRow >= 0 && keepSelection && !pressModifiers) {
                            browser.select(startRow, pressModifiers)
                        }
                        banding = false
                        dragging = false
                    }
                    onCanceled: {
                        banding = false
                        dragging = false
                    }
                    onDoubleClicked: mouse => {
                        const row = files.rowAt(mouse.x, mouse.y)
                        if (row >= 0 && mouse.button === Qt.LeftButton)
                            browser.activate(row)
                    }

                    Rectangle {
                        visible: pointer.banding
                        x: Math.min(pointer.startX, pointer.mouseX)
                        y: Math.min(pointer.startY, pointer.mouseY)
                        width: Math.abs(pointer.mouseX - pointer.startX)
                        height: Math.abs(pointer.mouseY - pointer.startY)
                        color: Qt.alpha(window.accent, 0.12)
                        border.color: window.accent
                    }
                }

                Item {
                    id: dragSource
                    property var payload: ({})
                    Drag.dragType: Drag.Automatic
                    Drag.supportedActions: Qt.CopyAction | Qt.MoveAction
                    Drag.proposedAction: Qt.CopyAction
                    Drag.mimeData: payload
                    Drag.onDragFinished: action => { Drag.active = false }
                }

                DropArea {
                    id: fileDrop
                    anchors.fill: views
                    onEntered: drag => drag.accepted = drag.hasUrls
                    onDropped: drop => {
                        if (drop.hasUrls) {
                            browser.action("drop", window.dragPayload(drop.urls, files.rowAt(drop.x, drop.y),
                                                                      drop.proposedAction === Qt.MoveAction))
                            drop.acceptProposedAction()
                        }
                    }
                }

                Component {
                    id: listView
                    ListView {
                        model: browser
                        delegate: Entry {}
                        currentIndex: -1
                        keyNavigationEnabled: false
                        clip: true
                        boundsBehavior: Flickable.StopAtBounds
                        ScrollBar.vertical: ScrollBar { x: parent.width; width: 12 }
                    }
                }
                Component {
                    id: gridView
                    GridView {
                        model: browser
                        delegate: Entry {}
                        currentIndex: -1
                        keyNavigationEnabled: false
                        cellWidth: files.cellWidth
                        cellHeight: files.cellHeight
                        clip: true
                        boundsBehavior: Flickable.StopAtBounds
                        ScrollBar.vertical: ScrollBar { x: parent.width; width: 12 }
                    }
                }
            }

            // Floating contextual action pill so selection never shifts the file view.
            Rectangle {
                id: selectionBar
                readonly property bool shown: window.hasSelection
                    || (!!window.capabilities.remote && (!!window.capabilities.upload || !!window.capabilities.download))
                // Keep the row laid out until the fade ends, so the pill does not collapse.
                readonly property bool showSelection: window.hasSelection || (!shown && visible)
                enabled: shown
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                anchors.bottomMargin: shown ? 12 : 4
                width: Math.min(parent.width - 24, selectionRow.implicitWidth + 20)
                height: 38
                radius: 10
                z: 10
                color: window.chrome
                border.color: window.line
                border.width: 1
                opacity: shown ? 1 : 0
                visible: opacity > 0
                Behavior on opacity { enabled: window.animations; NumberAnimation { duration: 130 } }
                Behavior on anchors.bottomMargin { enabled: window.animations; NumberAnimation { duration: 150; easing.type: Easing.OutCubic } }

                RowLayout {
                    id: selectionRow
                    anchors.centerIn: parent
                    spacing: 4

                    LabelText {
                        visible: selectionBar.showSelection
                        text: qsTr("%n selected", "", browser.selectionCount)
                        color: window.accent
                        font.weight: Font.DemiBold
                        Layout.rightMargin: 6
                    }
                    Tool {
                        text: qsTr("Cut")
                        icon.name: "edit-cut"
                        visible: !!window.capabilities.local && selectionBar.showSelection
                        onClicked: browser.action("cut", "")
                    }
                    Tool {
                        text: qsTr("Copy")
                        icon.name: "edit-copy"
                        visible: selectionBar.showSelection
                        onClicked: browser.action("copy", "")
                    }
                    Tool {
                        text: qsTr("Rename")
                        icon.name: "edit-rename"
                        visible: !!window.capabilities.rename && selectionBar.showSelection
                        enabled: browser.selectionCount === 1
                        onClicked: window.ask("rename", qsTr("Rename"), qsTr("New name"), files.currentItemName())
                    }
                    Tool {
                        text: window.capabilities.local ? qsTr("Trash") : qsTr("Delete")
                        icon.name: "user-trash"
                        visible: !!window.capabilities.delete && selectionBar.showSelection
                        onClicked: window.confirmRemoval(window.capabilities.local ? "trash" : "delete")
                    }
                    Tool {
                        text: qsTr("Upload")
                        icon.name: "document-send"
                        visible: !!window.capabilities.remote && !!window.capabilities.upload
                        onClicked: uploadPicker.open()
                    }
                    Tool {
                        text: qsTr("Download")
                        icon.name: "document-save-as"
                        visible: !!window.capabilities.remote && !!window.capabilities.download
                        enabled: window.hasSelection
                        onClicked: {
                            destinationPicker.command = "download"
                            destinationPicker.open()
                        }
                    }
                }
            }
        }
        }
    }

    component FileIcon: IconImage {
        required property string themeName
        // Folders in the accent color; every other icon comes from the system theme.
        readonly property bool folder: themeName === "folder"
        name: folder ? "" : themeName
        source: folder ? "qrc:/qt/qml/CortexIO/icons/folder-" + (window.dark ? "dark" : "light") + ".svg" : ""
        // Breeze draws icons below 32 px as monochrome symbols; scale the colored variant down instead.
        readonly property int edge: window.grid ? window.iconSize : 32
        sourceSize.width: edge
        sourceSize.height: edge
        fillMode: Image.PreserveAspectFit
        smooth: true
        mipmap: true
        Accessible.ignored: true
    }

    component Entry: Rectangle {
        id: entry
        required property string entryName
        required property string entryKind
        required property string entrySize
        required property string entryModified
        required property bool entryDirectory
        required property bool entrySelected
        required property string entryIcon
        required property string entryThumbnail
        required property int entryId
        readonly property string themeName: entryIcon || (entryDirectory ? "folder" : "text-x-generic")

        Component.onCompleted: metadataRequest.restart()
        onEntryIdChanged: metadataRequest.restart()

        Timer {
            id: metadataRequest
            interval: 0
            onTriggered: browser.requestMetadata(entry.entryId)
        }

        readonly property string displayName: {
            if (window.showExtensions || entry.entryDirectory)
                return entry.entryName
            const dot = entry.entryName.lastIndexOf(".")
            return dot > 0 ? entry.entryName.slice(0, dot) : entry.entryName
        }

        width: window.grid ? files.cellWidth - 4 : ListView.view?.width ?? 0
        height: window.grid ? files.cellHeight - 4 : files.rowHeight
        radius: window.grid ? 6 : 4
        color: entrySelected ? window.selected : (window.hoveredRow === entryId ? window.hover : "transparent")
        Behavior on color { enabled: window.animations; ColorAnimation { duration: 110 } }
        border.color: views.item?.currentIndex === entryId && files.activeFocus ? window.accent : "transparent"
        Accessible.role: Accessible.ListItem
        Accessible.name: entryName
        Accessible.description: [entryKind, entrySize, entryModified].filter(Boolean).join(", ")
        Accessible.selectable: true
        Accessible.selected: entrySelected
        Accessible.onPressAction: browser.activate(entryId)

        Loader {
            anchors.fill: parent
            sourceComponent: window.grid ? tile : row
        }

        Component {
            id: row
            RowLayout {
                spacing: 0
                Item {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: 10
                        anchors.rightMargin: 8
                        spacing: 7
                        FileIcon {
                            themeName: entry.themeName
                            Layout.preferredWidth: 20
                            Layout.preferredHeight: 20
                        }
                        LabelText {
                            Layout.fillWidth: true
                            text: entry.displayName
                        }
                    }
                }
                LabelText { text: entry.entryModified; color: window.muted; Layout.preferredWidth: files.dateWidth; leftPadding: 8 }
                LabelText { text: qsTranslate("Places", entry.entryKind); color: window.muted; Layout.preferredWidth: files.kindWidth; leftPadding: 8 }
                LabelText {
                    text: entry.entrySize
                    color: window.muted
                    Layout.preferredWidth: files.sizeWidth
                    horizontalAlignment: Text.AlignRight
                    rightPadding: 12
                }
            }
        }
        Component {
            id: tile
            ColumnLayout {
                spacing: 4
                anchors.topMargin: 5
                Item {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.preferredWidth: window.iconSize + 8
                    Layout.preferredHeight: window.iconSize + 8

                    Image {
                        id: thumbnail
                        anchors.fill: parent
                        source: entry.entryThumbnail
                        // 128 px thumbnails, or the 256 px size where icons are larger on screen.
                        readonly property int edge: (window.iconSize + 8) * Screen.devicePixelRatio > 128 ? 256 : 128
                        sourceSize.width: edge
                        sourceSize.height: edge
                        asynchronous: true
                        fillMode: Image.PreserveAspectFit
                        visible: status === Image.Ready
                        Accessible.ignored: true
                    }
                    // A hairline keeps light images apart from a light background.
                    Rectangle {
                        visible: thumbnail.visible
                        anchors.centerIn: thumbnail
                        width: thumbnail.paintedWidth + 2
                        height: thumbnail.paintedHeight + 2
                        color: "transparent"
                        border.color: window.line
                    }
                    FileIcon {
                        anchors.fill: parent
                        themeName: entry.themeName
                        visible: thumbnail.status !== Image.Ready
                    }
                }
                LabelText {
                    // A zero-width space lets long names wrap before the extension.
                    text: entry.displayName.replace(/\.(?=[^.]+$)/, "\u200b.")
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                    maximumLineCount: 2
                    Layout.fillWidth: true
                    Layout.leftMargin: 5
                    Layout.rightMargin: 5
                }
                Item { Layout.fillHeight: true }
            }
        }
    }

    footer: ColumnLayout {
        spacing: 0
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: browser.error ? 36 : 0
            visible: !!browser.error
            color: Qt.alpha(window.danger, 0.12)
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 12
                anchors.rightMargin: 8
                LabelText {
                    Layout.fillWidth: true
                    text: browser.error
                    color: window.danger
                    Accessible.name: browser.error
                    ToolTip.visible: extHover.hovered
                    ToolTip.text: text
                    HoverHandler { id: extHover }
                }
                Tool {
                    visible: browser.error.startsWith("Conflict:")
                    text: qsTr("Skip existing")
                    onClicked: browser.action("paste-skip", "")
                }
                Tool {
                    visible: browser.error.startsWith("Conflict:")
                    text: qsTr("Keep both")
                    onClicked: browser.action("paste-keep", "")
                }
                Tool {
                    visible: browser.error.startsWith("Connection lost:")
                    text: qsTr("Resume")
                    icon.name: "media-playback-start"
                    onClicked: browser.action("transfer-resume", "")
                }
                Tool {
                    visible: browser.error.startsWith("Connection lost:")
                    text: qsTr("Discard")
                    onClicked: browser.action("transfer-discard", "")
                }
                Tool {
                    text: qsTr("Dismiss message")
                    icon.name: "dialog-close"
                    display: AbstractButton.IconOnly
                    onClicked: browser.action("dismiss-error", "")
                }
            }
        }
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 28
            color: window.chrome
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 10
                anchors.rightMargin: 8
                spacing: 14

                LabelText {
                    text: qsTr("%n item(s)", "", views.item?.count ?? 0)
                }
                LabelText {
                    visible: window.hasSelection
                    text: qsTr("%n selected", "", browser.selectionCount) + (browser.selectionSize ? ", " + browser.selectionSize : "")
                }
                LabelText {
                    Layout.fillWidth: true
                    text: operationDialog.visible ? "" : qsTranslate("Browser", browser.status)
                    horizontalAlignment: Text.AlignRight
                    color: window.muted
                }
                LabelText {
                    visible: !!browser.freeSpace && !browser.busy
                    text: browser.freeSpace
                    color: window.muted
                }
                ProgressBar {
                    visible: browser.busy && !operationDialog.visible
                    value: Math.max(0, browser.progress)
                    indeterminate: visible && browser.progress < 0
                    Layout.preferredWidth: 112
                    Accessible.name: qsTr("Operation progress")
                }
                Tool {
                    visible: browser.operationActive && !operationDialog.visible
                    text: qsTr("Progress")
                    implicitHeight: 24
                    enabled: !window.blockingDialogOpen
                    onClicked: operationDialog.open()
                }
                Tool {
                    visible: browser.busy && !operationDialog.visible
                    text: qsTr("Cancel operation")
                    icon.name: "process-stop"
                    implicitHeight: 24
                    display: AbstractButton.IconOnly
                    onClicked: browser.action("cancel", "")
                }
                Slider {
                    id: zoom
                    visible: window.grid
                    from: 24
                    to: 96
                    stepSize: 8
                    snapMode: Slider.SnapAlways
                    value: window.iconSize
                    Layout.preferredWidth: 130
                    focusPolicy: Qt.NoFocus
                    Accessible.name: qsTr("Icon size")
                    onMoved: if (value !== window.iconSize) browser.action("icon-size", String(value))
                    ToolTip.visible: hovered || pressed
                    ToolTip.text: qsTr("Icon size: %1 px").arg(value)
                    ToolTip.delay: 500
                    // Drawn here because the KDE style takes its colors from the system scheme.
                    background: Rectangle {
                        x: zoom.leftPadding
                        y: zoom.topPadding + (zoom.availableHeight - height) / 2
                        width: zoom.availableWidth
                        height: 4
                        radius: 2
                        color: window.line
                        Rectangle {
                            width: zoom.visualPosition * parent.width
                            height: parent.height
                            radius: 2
                            color: window.accent
                        }
                    }
                    handle: Rectangle {
                        x: zoom.leftPadding + zoom.visualPosition * (zoom.availableWidth - width)
                        y: zoom.topPadding + (zoom.availableHeight - height) / 2
                        width: 14
                        height: 14
                        radius: 7
                        color: zoom.pressed ? window.accent : window.canvas
                        border.color: window.accent
                        border.width: 2
                    }
                }
            }
        }
    }

    Menu {
        id: newMenu
        MenuItem {
            text: qsTr("Folder…")
            enabled: window.capabilities.mkdir || window.capabilities.local
            onTriggered: window.ask("mkdir", qsTr("New folder"), qsTr("Folder name"), "")
        }
        MenuItem {
            text: qsTr("Empty file…")
            enabled: window.capabilities.local
            onTriggered: window.ask("touch", qsTr("New file"), qsTr("File name"), "")
        }
    }

    Menu {
        id: actionsMenu
        MenuItem {
            text: qsTr("Open")
            icon.name: "document-open"
            visible: window.contextVisible("open")
            height: visible ? implicitHeight : 0
            enabled: views.item?.currentIndex >= 0 && window.hasSelection
            onTriggered: browser.activate(views.item.currentIndex)
        }
        MenuItem {
            text: qsTr("Open with…")
            icon.name: "system-run"
            visible: window.contextVisible("open-with")
            height: visible ? implicitHeight : 0
            enabled: window.capabilities.local && browser.selectionCount === 1
            onTriggered: window.ask("open-with", qsTr("Open with"), qsTr("Application executable"), "")
        }
        MenuItem {
            text: qsTr("Open location in terminal")
            icon.name: "utilities-terminal"
            icon.color: "transparent"
            visible: window.contextVisible("terminal")
            height: visible ? implicitHeight : 0
            enabled: window.capabilities.local
            onTriggered: browser.action("terminal", "")
        }
        MenuSeparator {}
        MenuItem {
            text: qsTr("Rename…")
            icon.name: "edit-rename"
            visible: window.contextVisible("rename")
            height: visible ? implicitHeight : 0
            enabled: window.capabilities.rename && browser.selectionCount === 1
            onTriggered: window.ask("rename", qsTr("Rename"), qsTr("New name"), files.currentItemName())
        }
        MenuItem {
            text: qsTr("Copy")
            icon.name: "edit-copy"
            visible: window.contextVisible("copy")
            height: visible ? implicitHeight : 0
            enabled: window.hasSelection
            onTriggered: browser.action("copy", "")
        }
        MenuItem {
            text: qsTr("Copy path")
            icon.name: "edit-copy-path"
            visible: window.contextVisible("copy-path")
            height: visible ? implicitHeight : 0
            enabled: window.hasSelection || window.capabilities.local
            onTriggered: browser.action("copy-path", "")
        }
        MenuItem {
            text: qsTr("Cut")
            icon.name: "edit-cut"
            visible: window.contextVisible("cut")
            height: visible ? implicitHeight : 0
            enabled: window.capabilities.local && window.hasSelection
            onTriggered: browser.action("cut", "")
        }
        MenuItem {
            text: qsTr("Paste")
            icon.name: "edit-paste"
            visible: window.contextVisible("paste")
            height: visible ? implicitHeight : 0
            enabled: window.capabilities.local || window.capabilities.remote
            onTriggered: browser.action("paste", "")
        }
        MenuItem {
            text: qsTr("New folder…")
            icon.name: "folder-new"
            visible: window.contextVisible("mkdir")
            height: visible ? implicitHeight : 0
            enabled: window.capabilities.mkdir || window.capabilities.local
            onTriggered: window.ask("mkdir", qsTr("New folder"), qsTr("Folder name"), "")
        }
        MenuItem {
            text: qsTr("Move to Trash…")
            icon.name: "user-trash"
            visible: window.capabilities.local && window.contextVisible("trash")
            height: visible ? implicitHeight : 0
            enabled: window.hasSelection
            onTriggered: window.confirmRemoval("trash")
        }
        MenuItem {
            text: qsTr("Restore")
            icon.name: "edit-undo"
            visible: browser.address.startsWith("trash:")
            height: visible ? implicitHeight : 0
            enabled: window.hasSelection
            onTriggered: browser.action("restore", "")
        }
        MenuItem {
            text: qsTr("Delete permanently…")
            icon.name: "edit-delete"
            visible: window.contextVisible("delete")
            height: visible ? implicitHeight : 0
            enabled: window.capabilities.delete && window.hasSelection
            onTriggered: window.confirmRemoval("delete")
        }
        MenuSeparator {}
        Menu {
            title: qsTr("Archive")
            icon.name: "package-x-generic"
            icon.color: "transparent"
            enabled: (window.capabilities.local || window.capabilities.archive) && window.contextVisible("archive")
            MenuItem {
                text: qsTr("Compress…")
                visible: window.capabilities.local
                height: visible ? implicitHeight : 0
                enabled: window.hasSelection
                onTriggered: archiveForm.open()
            }
            MenuItem {
                text: qsTr("Extract here")
                visible: window.capabilities.local
                height: visible ? implicitHeight : 0
                enabled: window.archiveSelected
                onTriggered: window.archiveAction("extract-archive", "")
            }
            MenuItem {
                text: qsTr("Extract to…")
                visible: window.capabilities.local
                height: visible ? implicitHeight : 0
                enabled: window.archiveSelected && browser.selectionCount === 1
                onTriggered: window.ask("extract-archive", qsTr("Extract to"), qsTr("New destination folder"),
                                        files.currentItemName().replace(window.archivePattern, ""))
            }
            MenuItem {
                text: qsTr("Extract selected…")
                visible: window.capabilities.archive
                height: visible ? implicitHeight : 0
                enabled: window.hasSelection
                onTriggered: window.ask("extract", qsTr("Extract selected"), qsTr("New destination folder"), "")
            }
            MenuItem {
                text: qsTr("Extract all…")
                visible: window.capabilities.archive
                height: visible ? implicitHeight : 0
                onTriggered: window.ask("extract-all", qsTr("Extract archive"), qsTr("New destination folder"), "")
            }
            MenuItem {
                text: qsTr("Verify archive")
                visible: window.capabilities.archive
                height: visible ? implicitHeight : 0
                onTriggered: browser.action("verify", "")
            }
        }
        MenuItem {
            text: qsTr("Permissions…")
            icon.name: "lock"
            visible: window.capabilities.local && window.contextVisible("permissions")
            height: visible ? implicitHeight : 0
            enabled: browser.selectionCount === 1
            onTriggered: {
                browser.action("properties", "")
                permissionsDialog.open()
            }
        }
        Repeater {
            model: window.plugins.filter(plugin => plugin.enabled && plugin.available)
            delegate: MenuItem {
                required property var modelData
                text: modelData.label
                onTriggered: browser.action("plugin-run", modelData.id)
            }
        }
        MenuItem {
            text: qsTr("Make available offline")
            icon.name: "folder-download"
            visible: window.capabilities.remote === true
            height: visible ? implicitHeight : 0
            enabled: window.hasSelection
            onTriggered: browser.action("pin-offline", "")
        }
        MenuItem {
            text: qsTr("Remove offline copy")
            icon.name: "edit-delete"
            visible: window.capabilities.remote === true
            height: visible ? implicitHeight : 0
            enabled: window.hasSelection
            onTriggered: browser.action("unpin-offline", "")
        }
        MenuItem {
            text: qsTr("Properties")
            icon.name: "document-properties"
            visible: window.contextVisible("properties")
            height: visible ? implicitHeight : 0
            enabled: window.hasSelection
            onTriggered: window.showProperties()
        }
    }

    Menu {
        id: placeMenu
        property var place: ({})
        readonly property bool savedConnection: place.group === "Network" && place.address !== "network:/"
        MenuItem { text: qsTr("Open"); onTriggered: window.go(placeMenu.place.address) }
        MenuItem {
            text: qsTr("Open in new tab")
            onTriggered: browser.action("new-tab", placeMenu.place.address)
        }
        MenuItem {
            text: qsTr("Empty Trash…")
            icon.name: "trash-empty"
            visible: placeMenu.place.address === "trash:/"
            height: visible ? implicitHeight : 0
            onTriggered: window.confirmRemoval("empty-trash")
        }
        MenuItem {
            text: qsTr("Mount")
            visible: (placeMenu.place.address || "").startsWith("mount:")
            onTriggered: browser.action("mount", placeMenu.place.device || placeMenu.place.address)
        }
        MenuItem {
            text: qsTr("Unmount")
            visible: !!placeMenu.place.device && !(placeMenu.place.address || "").startsWith("mount:")
            onTriggered: browser.action("unmount", placeMenu.place.device)
        }
        MenuItem {
            text: qsTr("Disconnect")
            visible: placeMenu.savedConnection
            onTriggered: browser.action("disconnect", placeMenu.place.address)
        }
        MenuItem {
            text: qsTr("Forget connection…")
            visible: placeMenu.savedConnection
            onTriggered: {
                forgetConnection.address = placeMenu.place.address
                forgetConnection.connectionName = placeMenu.place.label
                forgetConnection.open()
            }
        }
    }

    Menu {
        id: sortMenu
        Repeater {
            model: [{id: "name", label: qsTr("Name")}, {id: "modified", label: qsTr("Date modified")},
                    {id: "kind", label: qsTr("Type")}, {id: "size", label: qsTr("Size")}]
            delegate: MenuItem {
                required property var modelData
                text: modelData.label
                checkable: true
                checked: window.preferences.sort === modelData.id
                onTriggered: browser.action("sort", modelData.id)
            }
        }
        MenuSeparator {}
        MenuItem {
            text: qsTr("Ascending")
            checkable: true
            checked: window.preferences.descending !== true
            onTriggered: if (window.preferences.descending === true) browser.action("descending", "")
        }
        MenuItem {
            text: qsTr("Descending")
            checkable: true
            checked: window.preferences.descending === true
            onTriggered: if (window.preferences.descending !== true) browser.action("descending", "")
        }
    }

    Menu {
        id: viewMenu
        MenuItem {
            text: qsTr("Details")
            icon.name: "view-list-details"
            checkable: true
            checked: !window.grid
            onTriggered: if (window.grid) browser.action("toggle-grid", "")
        }
        MenuItem {
            text: qsTr("Icons")
            icon.name: "view-list-icons"
            checkable: true
            checked: window.grid
            onTriggered: if (!window.grid) browser.action("toggle-grid", "")
        }
        MenuSeparator {}
        MenuItem {
            text: qsTr("Show hidden files")
            checkable: true
            checked: window.preferences.hidden === true
            onTriggered: browser.action("hidden", "")
        }
        MenuItem {
            text: qsTr("Show file extensions")
            checkable: true
            checked: window.showExtensions
            onTriggered: browser.action("toggle-extensions", "")
        }
    }

    Menu {
        id: settingsMenu
        Menu {
            title: qsTr("Language")
            Repeater {
                model: [{id: "en", label: "English"}, {id: "de", label: "Deutsch"}, {id: "es", label: "Español"}]
                delegate: MenuItem {
                    required property var modelData
                    text: modelData.label
                    checkable: true
                    checked: (window.preferences.language || "en") === modelData.id
                    onTriggered: browser.action("language", modelData.id)
                }
            }
        }
        Menu {
            title: qsTr("Appearance")
            Repeater {
                model: [{id: "system", label: qsTr("System")},
                        {id: "light", label: qsTr("Light")}, {id: "dark", label: qsTr("Dark")}]
                delegate: MenuItem {
                    required property var modelData
                    text: modelData.label
                    checkable: true
                    checked: (window.preferences.theme || "system") === modelData.id
                    onTriggered: browser.action("theme", modelData.id)
                }
            }
        }
        MenuItem {
            text: qsTr("Animations")
            checkable: true
            checked: window.animations
            onTriggered: browser.action("toggle-animations", "")
        }
        MenuItem { text: qsTr("Context menu…"); onTriggered: contextMenuConfig.open() }
        MenuItem { text: qsTr("Extensions…"); onTriggered: extensions.open() }
        MenuSeparator {}
        MenuItem { text: qsTr("Edit settings file…"); onTriggered: browser.action("edit-settings", "") }
    }

    component CenterDialog: Dialog {
        parent: Overlay.overlay
        anchors.centerIn: parent
        width: Math.min(450, window.width - 30)
        modal: true
        closePolicy: Popup.CloseOnEscape
        onClosed: files.forceActiveFocus()
    }

    Timer {
        interval: 300
        running: browser.operationActive && !window.editing && !window.closePending
            && !operationDialog.visible && !operationDialog.hiddenForOperation
        onTriggered: operationDialog.open()
    }

    Dialog {
        id: operationDialog
        property bool hiddenForOperation: false
        parent: Overlay.overlay
        x: parent.width - width - 16
        y: Math.max(0, parent.height - height - 46)
        width: Math.min(390, window.width - 32)
        title: qsTr("File operation")
        modal: false
        focus: false
        closePolicy: Popup.NoAutoClose

        contentItem: ColumnLayout {
            LabelText {
                Layout.fillWidth: true
                text: qsTranslate("Browser", browser.status)
                wrapMode: Text.Wrap
            }
            ProgressBar {
                Layout.fillWidth: true
                value: Math.max(0, browser.progress)
                indeterminate: operationDialog.visible && browser.progress < 0
                Accessible.name: qsTr("Operation progress")
            }
        }
        footer: DialogButtonBox {
            Button {
                text: qsTr("Hide")
                DialogButtonBox.buttonRole: DialogButtonBox.ActionRole
                onClicked: {
                    operationDialog.hiddenForOperation = true
                    operationDialog.close()
                }
            }
            Button {
                text: qsTr("Cancel operation")
                DialogButtonBox.buttonRole: DialogButtonBox.ActionRole
                onClicked: browser.action("cancel", "")
            }
        }
    }

    CenterDialog {
        id: form
        property string command
        standardButtons: Dialog.Ok | Dialog.Cancel
        onOpened: formField.forceActiveFocus()
        onAccepted: if (formField.text.length) {
            if (["extract", "extract-all", "extract-archive"].includes(command))
                window.archiveAction(command, formField.text)
            else
                browser.action(command, formField.text)
        }
        ColumnLayout {
            anchors.left: parent.left
            anchors.right: parent.right
            LabelText { id: formLabel }
            TextField {
                id: formField
                Layout.fillWidth: true
                Accessible.name: formLabel.text
                selectByMouse: true
                onActiveFocusChanged: if (activeFocus) selectAll()
                onAccepted: if (text.length) form.accept()
                onTextChanged: {
                    const ok = form.standardButton(Dialog.Ok)
                    if (ok)
                        ok.enabled = text.length > 0
                }
            }
        }
    }

    CenterDialog {
        id: removal
        property string command
        title: command === "trash" ? qsTr("Move to Trash?")
            : command === "empty-trash" ? qsTr("Empty Trash?")
            : qsTr("Delete permanently?")
        standardButtons: Dialog.Yes | Dialog.Cancel
        onAccepted: browser.action(command, "")
        onOpened: standardButton(Dialog.Cancel)?.forceActiveFocus()
        contentItem: Label {
            text: removal.command === "trash"
                ? qsTr("Move %n selected item(s) to Trash?", "", browser.selectionCount)
                : removal.command === "empty-trash"
                ? qsTr("Permanently delete all items in Trash? This cannot be undone.")
                : qsTr("Permanently delete %n selected item(s)? This cannot be undone.", "", browser.selectionCount)
            color: window.ink
            wrapMode: Text.WordWrap
        }
    }

    CenterDialog {
        id: forgetConnection
        property string address
        property string connectionName
        title: qsTr("Forget network connection?")
        standardButtons: Dialog.Yes | Dialog.Cancel
        onAccepted: browser.action("forget-connection", address)
        onOpened: standardButton(Dialog.Cancel)?.forceActiveFocus()
        contentItem: Label {
            text: qsTr("Remove the saved connection “%1”?").arg(forgetConnection.connectionName)
            textFormat: Text.PlainText
            color: window.ink
            wrapMode: Text.WordWrap
        }
    }

    CenterDialog {
        id: properties
        title: qsTr("Properties")
        width: Math.min(500, window.width - 30)
        standardButtons: Dialog.Close
        readonly property var info: browser.details.startsWith("{") ? window.parse(browser.details, null) : null
        contentItem: ScrollView {
            implicitHeight: Math.min(400, propCol.implicitHeight + 12)
            contentWidth: availableWidth
            ColumnLayout {
                id: propCol
                width: parent.width
                spacing: 10

                // Structured Dolphin-style view for single local items
                ColumnLayout {
                    visible: !!properties.info && properties.info.single === true
                    Layout.fillWidth: true
                    spacing: 8

                    RowLayout {
                        spacing: 12
                        FileIcon {
                            themeName: views.item?.currentItem?.themeName || "text-x-generic"
                            Layout.preferredWidth: 40
                            Layout.preferredHeight: 40
                        }
                        ColumnLayout {
                            spacing: 2
                            Layout.fillWidth: true
                            LabelText {
                                text: properties.info?.name || ""
                                font.weight: Font.DemiBold
                                font.pointSize: Qt.application.font.pointSize + 2
                                Layout.fillWidth: true
                            }
                            LabelText {
                                text: qsTranslate("Places", properties.info?.kind || "")
                                color: window.muted
                                Layout.fillWidth: true
                            }
                        }
                    }

                    Divider { Layout.fillWidth: true }

                    GridLayout {
                        columns: 2
                        columnSpacing: 14
                        rowSpacing: 6
                        Layout.fillWidth: true

                        LabelText { text: qsTr("Location:"); color: window.muted }
                        LabelText { text: properties.info?.location || ""; Layout.fillWidth: true; wrapMode: Text.WrapAnywhere }

                        LabelText { text: qsTr("Size:"); color: window.muted }
                        LabelText {
                            text: properties.info
                                ? (properties.info.size + " (" + properties.info.bytes + " B)"
                                   + (properties.info.items !== null && properties.info.items !== undefined ? " · " + properties.info.items + " items" : ""))
                                : ""
                            Layout.fillWidth: true
                        }

                        LabelText { text: qsTr("Modified:"); color: window.muted; visible: !!(properties.info?.modified) }
                        LabelText { text: properties.info?.modified || ""; visible: !!(properties.info?.modified); Layout.fillWidth: true }

                        LabelText { text: qsTr("Accessed:"); color: window.muted; visible: !!(properties.info?.accessed) }
                        LabelText { text: properties.info?.accessed || ""; visible: !!(properties.info?.accessed); Layout.fillWidth: true }

                        LabelText { text: qsTr("Created:"); color: window.muted; visible: !!(properties.info?.created) }
                        LabelText { text: properties.info?.created || ""; visible: !!(properties.info?.created); Layout.fillWidth: true }

                        LabelText { text: qsTr("Owner:"); color: window.muted }
                        LabelText { text: properties.info?.owner || ""; Layout.fillWidth: true }

                        LabelText { text: qsTr("Permissions:"); color: window.muted }
                        LabelText { text: properties.info?.permissions || ""; Layout.fillWidth: true }

                        LabelText { text: qsTr("Link target:"); color: window.muted; visible: !!(properties.info?.target) }
                        LabelText { text: properties.info?.target || ""; visible: !!(properties.info?.target); Layout.fillWidth: true; wrapMode: Text.WrapAnywhere }
                    }

                    RowLayout {
                        spacing: 8
                        Layout.topMargin: 4
                        Button {
                            text: qsTr("Permissions…")
                            visible: !!window.capabilities.local
                            onClicked: {
                                properties.close()
                                permissionsDialog.open()
                            }
                        }
                        Button {
                            text: qsTr("Copy path")
                            onClicked: browser.action("copy-path", "")
                        }
                    }
                }

                // Fallback plain text view for multi-selection, remote, or loading state
                TextArea {
                    id: details
                    visible: !properties.info || properties.info.single !== true
                    Layout.fillWidth: true
                    text: browser.details
                    readOnly: true
                    selectByMouse: true
                    wrapMode: Text.Wrap
                    background: null
                }
            }
        }
    }

    CenterDialog {
        id: permissionsDialog
        title: qsTr("Permissions")
        property int modeValue: 0
        readonly property string octalString: "0" + modeValue.toString(8).padStart(3, "0")
        function loadFromDetails() {
            const info = browser.details.startsWith("{") ? window.parse(browser.details, null) : null
            if (info && info.mode !== undefined)
                modeValue = Number(info.mode) & 0o777
        }
        onOpened: loadFromDetails()
        Connections {
            target: browser
            function onDetailsChanged() {
                if (permissionsDialog.visible)
                    permissionsDialog.loadFromDetails()
            }
        }
        standardButtons: Dialog.Ok | Dialog.Cancel
        onAccepted: browser.action("chmod", octalString)
        contentItem: ColumnLayout {
            spacing: 10
            LabelText {
                text: files.currentItemName()
                font.weight: Font.DemiBold
                Layout.fillWidth: true
            }
            GridLayout {
                columns: 4
                columnSpacing: 12
                rowSpacing: 6
                LabelText { text: "" }
                LabelText { text: qsTr("Read"); color: window.muted }
                LabelText { text: qsTr("Write"); color: window.muted }
                LabelText { text: qsTr("Execute"); color: window.muted }

                Repeater {
                    model: [
                        {label: qsTr("Owner"), shift: 6},
                        {label: qsTr("Group"), shift: 3},
                        {label: qsTr("Others"), shift: 0}
                    ]
                    delegate: RowLayout {
                        required property var modelData
                        Layout.columnSpan: 4
                        Layout.fillWidth: true
                        spacing: 12
                        LabelText { text: modelData.label; Layout.minimumWidth: implicitWidth }
                        CheckBox {
                            checked: ((permissionsDialog.modeValue >> modelData.shift) & 4) !== 0
                            onToggled: permissionsDialog.modeValue ^= (4 << modelData.shift)
                        }
                        CheckBox {
                            checked: ((permissionsDialog.modeValue >> modelData.shift) & 2) !== 0
                            onToggled: permissionsDialog.modeValue ^= (2 << modelData.shift)
                        }
                        CheckBox {
                            checked: ((permissionsDialog.modeValue >> modelData.shift) & 1) !== 0
                            onToggled: permissionsDialog.modeValue ^= (1 << modelData.shift)
                        }
                    }
                }
            }
            LabelText {
                text: qsTr("Octal: %1").arg(permissionsDialog.octalString)
                color: window.muted
            }
        }
    }

    CenterDialog {
        id: archiveForm
        title: qsTr("Compress")
        standardButtons: Dialog.Ok | Dialog.Cancel
        readonly property string extension: archiveFormat.currentText
        readonly property bool encryptable: extension === "7z" || extension === "zip"
        readonly property bool valid: archiveName.text.trim().length > 0
            && (!encryptable || archivePass.text === archiveConfirm.text)
        onValidChanged: {
            const ok = standardButton(Dialog.Ok)
            if (ok)
                ok.enabled = valid
        }
        onOpened: {
            const name = browser.selectionCount === 1 ? files.currentItemName() : ""
            archiveName.text = name.replace(/\.[^.\/]+$/, "") || "archive"
            archiveName.forceActiveFocus()
            archiveName.selectAll()
        }
        onClosed: {
            archivePass.clear()
            archiveConfirm.clear()
            files.forceActiveFocus()
        }
        onAccepted: if (valid)
            browser.action("create-archive", JSON.stringify({
                path: archiveName.text.trim() + "." + extension,
                level: compression.value,
                password: encryptable ? archivePass.text : ""
            }))
        contentItem: GridLayout {
            columns: 2
            columnSpacing: 12
            rowSpacing: 8
            LabelText { text: qsTr("Name") }
            RowLayout {
                Layout.fillWidth: true
                TextField {
                    id: archiveName
                    Layout.fillWidth: true
                    Accessible.name: qsTr("Archive name")
                    selectByMouse: true
                    onAccepted: if (archiveForm.valid) archiveForm.accept()
                }
                ComboBox {
                    id: archiveFormat
                    model: ["7z", "zip", "tar.gz", "tar.zst", "tar.xz"]
                    Accessible.name: qsTr("Archive format")
                }
            }
            LabelText { text: qsTr("Compression") }
            RowLayout {
                SpinBox { id: compression; from: 0; to: 9; value: 6; Accessible.name: qsTr("Compression level") }
                LabelText {
                    Layout.fillWidth: true
                    color: window.muted
                    text: compression.value === 0 ? qsTr("store") : compression.value < 4 ? qsTr("fast")
                        : compression.value < 8 ? qsTr("normal") : qsTr("maximum")
                }
            }
            LabelText { text: qsTr("Password"); enabled: archiveForm.encryptable }
            TextField {
                id: archivePass
                Layout.fillWidth: true
                enabled: archiveForm.encryptable
                echoMode: TextInput.Password
                placeholderText: archiveForm.encryptable ? qsTr("Optional") : qsTr("Not available for %1").arg(archiveForm.extension)
                Accessible.name: qsTr("Password")
            }
            LabelText { text: qsTr("Confirm"); enabled: archiveForm.encryptable }
            TextField {
                id: archiveConfirm
                Layout.fillWidth: true
                enabled: archiveForm.encryptable && archivePass.text.length > 0
                echoMode: TextInput.Password
                Accessible.name: qsTr("Confirm password")
            }
            LabelText {
                Layout.columnSpan: 2
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                color: archivePass.text !== archiveConfirm.text && archiveConfirm.text ? window.danger : window.muted
                text: archivePass.text !== archiveConfirm.text && archiveConfirm.text ? qsTr("The passwords do not match.")
                    : archiveForm.extension === "zip" && archivePass.text ? qsTr("ZIP encrypts contents with AES-256; file names stay visible.")
                    : archiveForm.extension === "7z" && archivePass.text ? qsTr("7z encrypts contents and file names with AES-256.")
                    : ""
                visible: text.length > 0
            }
        }
    }

    CenterDialog {
        id: archivePassword
        title: qsTr("Encrypted archive")
        standardButtons: Dialog.Ok | Dialog.Cancel
        onOpened: archiveSecret.forceActiveFocus()
        onAccepted: {
            if (archiveSecret.text)
                browser.action("extract-password", archiveSecret.text)
            archiveSecret.clear()
        }
        onRejected: window.pendingArchive = false
        onClosed: archiveSecret.clear()
        contentItem: ColumnLayout {
            LabelText {
                text: qsTr("Enter the password for this archive.")
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
            }
            TextField {
                id: archiveSecret
                Layout.fillWidth: true
                echoMode: TextInput.Password
                Accessible.name: qsTr("Archive password")
                onAccepted: archivePassword.accept()
            }
        }
    }

    CenterDialog {
        id: connection
        title: qsTr("Add network connection")
        standardButtons: Dialog.Ok | Dialog.Cancel
        readonly property bool cleartext: /^ftp:\/\//i.test(endpoint.text.trim())
        readonly property bool valid: connectionName.text.trim().length > 0 && endpoint.text.trim().length > 0
            && (!cleartext || cleartextConfirmed.checked)
        onValidChanged: {
            const ok = standardButton(Dialog.Ok)
            if (ok)
                ok.enabled = valid
        }
        onOpened: {
            connectionName.clear()
            endpoint.clear()
            username.clear()
            password.clear()
            cleartextConfirmed.checked = false
            standardButton(Dialog.Ok).enabled = valid
            connectionName.forceActiveFocus()
        }
        onClosed: password.clear()
        onAccepted: {
            if (valid) {
                browser.action("save-connection", JSON.stringify({
                    name: connectionName.text.trim(),
                    endpoint: endpoint.text.trim(),
                    username: username.text,
                    password: password.text
                }))
            }
        }
        contentItem: ColumnLayout {
            LabelText { text: qsTr("Name") }
            TextField { id: connectionName; Layout.fillWidth: true; Accessible.name: qsTr("Connection name") }
            LabelText { text: qsTr("Endpoint") }
            TextField {
                id: endpoint
                Layout.fillWidth: true
                placeholderText: "sftp://host, ftps://host, smb://host/share, https://host/webdav/"
                Accessible.name: qsTr("Endpoint")
            }
            LabelText {
                visible: connection.cleartext
                Layout.fillWidth: true
                Layout.maximumWidth: 400
                wrapMode: Text.WordWrap
                color: window.danger
                text: qsTr("ftp:// is unencrypted: the password and all files travel in clear text. Use ftps:// when the server supports it.")
            }
            CheckBox {
                id: cleartextConfirmed
                visible: connection.cleartext
                text: qsTr("Use unencrypted FTP anyway")
            }
            LabelText { text: qsTr("Username") }
            TextField {
                id: username
                Layout.fillWidth: true
                placeholderText: /^ftps?:\/\//i.test(endpoint.text.trim()) ? qsTr("Empty for anonymous") : ""
                Accessible.name: qsTr("Username")
            }
            LabelText { text: qsTr("Password") }
            TextField {
                id: password
                echoMode: TextInput.Password
                Layout.fillWidth: true
                inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText
                Accessible.name: qsTr("Password")
            }
        }
    }

    CenterDialog {
        id: contextMenuConfig
        title: qsTr("Context menu")
        standardButtons: Dialog.Close
        contentItem: ColumnLayout {
            spacing: 8
            ScrollView {
                Layout.fillWidth: true
                implicitHeight: Math.min(320, contextList.implicitHeight)
                contentWidth: availableWidth
                Column {
                    id: contextList
                    width: parent.width
                    Repeater {
                        model: window.contextItems
                        delegate: CheckBox {
                            required property var modelData
                            width: parent.width
                            text: modelData.label
                            checked: window.contextVisible(modelData.id)
                            onToggled: browser.action("toggle-context-item", modelData.id)
                        }
                    }
                }
            }
            Button {
                text: qsTr("Edit settings.json…")
                onClicked: browser.action("edit-settings", "")
            }
        }
    }

    CenterDialog {
        id: extensions
        title: qsTr("Extensions")
        standardButtons: Dialog.Close
        contentItem: ScrollView {
            implicitHeight: Math.min(300, pluginList.implicitHeight)
            contentWidth: availableWidth
            Column {
                id: pluginList
                width: parent.width
                Label {
                    visible: window.plugins.length === 0
                    text: qsTr("No extensions installed.")
                    color: window.muted
                }
                Repeater {
                    model: window.plugins
                    delegate: RowLayout {
                        required property var modelData
                        width: parent.width
                        CheckBox {
                            text: modelData.label
                            checked: modelData.enabled
                            enabled: modelData.available
                            Layout.fillWidth: true
                            onToggled: browser.action(checked ? "plugin-enable" : "plugin-disable", modelData.id)
                        }
                        Button {
                            text: qsTr("Run")
                            enabled: modelData.available && modelData.enabled
                            onClicked: browser.action("plugin-run", modelData.id)
                        }
                    }
                }
            }
        }
    }

    FolderDialog {
        id: destinationPicker
        property string command
        title: qsTr("Choose a destination folder")
        onAccepted: browser.action(command, String(selectedFolder))
    }

    FileDialog {
        id: uploadPicker
        title: qsTr("Select files to upload")
        fileMode: FileDialog.OpenFiles
        onAccepted: browser.action("upload", JSON.stringify(Array.from(selectedFiles, String)))
    }

    Shortcut { sequence: "Ctrl+L"; onActivated: window.editAddress() }
    Shortcut { sequence: "Ctrl+F"; onActivated: searchField.forceActiveFocus() }
    Shortcut { sequence: "Ctrl+T"; onActivated: browser.action("new-tab", "") }
    Shortcut {
        sequence: "Ctrl+W"
        onActivated: {
            if (browser.tabs.length > 1)
                browser.action("close-tab", String(browser.currentTab))
            else
                window.close()
        }
    }
    Shortcut { sequence: "F5"; onActivated: browser.action("refresh", "") }
    Shortcut { sequence: "Alt+Left"; onActivated: browser.action("back", "") }
    Shortcut { sequence: "Alt+Right"; onActivated: browser.action("forward", "") }
    // Mouse side buttons, attached to the root item so they work over every part of the window.
    TapHandler {
        parent: window.contentItem.parent
        acceptedButtons: Qt.BackButton | Qt.ForwardButton
        enabled: !window.blockingDialogOpen
        onTapped: (point, button) => browser.action(button === Qt.BackButton ? "back" : "forward", "")
    }
    Shortcut { sequence: "Alt+Up"; onActivated: browser.action("up", "") }
    Shortcut {
        sequence: "Ctrl+C"
        enabled: !window.editing && window.hasSelection
        onActivated: browser.action("copy", "")
    }
    Shortcut {
        sequence: "Ctrl+X"
        enabled: !window.editing && window.capabilities.local && window.hasSelection
        onActivated: browser.action("cut", "")
    }
    Shortcut {
        sequence: "Ctrl+V"
        enabled: !window.editing && window.capabilities.local
        onActivated: browser.action("paste", "")
    }
    Shortcut {
        sequence: "Ctrl+A"
        enabled: !window.editing
        onActivated: browser.action("select-all", "")
    }
    Shortcut {
        sequence: "F2"
        enabled: !window.editing && window.capabilities.rename && browser.selectionCount === 1
        onActivated: window.ask("rename", qsTr("Rename"), qsTr("New name"), files.currentItemName())
    }
    Shortcut {
        sequence: qsTr("Delete")
        enabled: !window.editing && window.capabilities.delete && window.hasSelection
        onActivated: window.confirmRemoval(window.capabilities.local ? "trash" : "delete")
    }
    Shortcut {
        sequence: "Shift+Delete"
        enabled: !window.editing && window.capabilities.delete && window.hasSelection
        onActivated: window.confirmRemoval("delete")
    }
}
