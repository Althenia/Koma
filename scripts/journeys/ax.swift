import AppKit
import ApplicationServices

let pid = pid_t(CommandLine.arguments[1])!
let app = AXUIElementCreateApplication(pid)
let source = CGEventSource(stateID: .hidSystemState)
var elements: [AXUIElement] = []

func value(_ element: AXUIElement, _ name: String) -> AnyObject? {
    var out: AnyObject?
    return AXUIElementCopyAttributeValue(element, name as CFString, &out) == .success ? out : nil
}

func frame(_ element: AXUIElement) -> [Double] {
    var origin = CGPoint.zero
    var size = CGSize.zero
    if let p = value(element, "AXPosition") { AXValueGetValue(p as! AXValue, .cgPoint, &origin) }
    if let s = value(element, "AXSize") { AXValueGetValue(s as! AXValue, .cgSize, &size) }
    return [origin.x, origin.y, size.width, size.height]
}

func window() -> AXUIElement? {
    if let listed = (value(app, "AXWindows") as? [AXUIElement])?.first(where: {
        value($0, "AXSubrole") as? String != "AXUnknown"
    }) { return listed }
    // During a Space or Stage Manager transition AXWindows can be empty even
    // though this application still exposes its main window and controls.
    guard let main = value(app, "AXMainWindow"), CFGetTypeID(main) == AXUIElementGetTypeID() else { return nil }
    let root = main as! AXUIElement
    guard value(root, "AXRole") as? String == "AXWindow",
          value(root, "AXSubrole") as? String != "AXUnknown" else { return nil }
    return root
}

func walk(_ element: AXUIElement, _ parent: Int, _ out: inout [[String: Any]]) {
    let index = elements.count
    elements.append(element)
    var node: [String: Any] = ["i": index, "up": parent, "frame": frame(element)]
    for (key, name) in [("role", "AXRole"), ("id", "AXIdentifier"), ("label", "AXDescription"), ("title", "AXTitle"), ("value", "AXValue"), ("hint", "AXPlaceholderValue")] {
        if let found = value(element, name) {
            if let text = found as? String { node[key] = text } else if let number = found as? NSNumber { node[key] = number }
        }
    }
    for (key, name) in [("selected", "AXSelected"), ("focused", "AXFocused"), ("expanded", "AXExpanded"), ("enabled", "AXEnabled")] {
        if let flag = value(element, name) as? Bool { node[key] = flag }
    }
    out.append(node)
    for child in (value(element, "AXChildren") as? [AXUIElement]) ?? [] where elements.count < 6000 {
        walk(child, index, &out)
    }
}

func post(_ event: CGEvent?, _ screen: Bool = false) {
    if screen { event?.post(tap: .cghidEventTap) } else { event?.postToPid(pid) }
    usleep(8000)
}

func flags(_ names: [String]) -> CGEventFlags {
    var out: CGEventFlags = []
    for name in names {
        switch name {
        case "cmd": out.insert(.maskCommand)
        case "shift": out.insert(.maskShift)
        case "alt": out.insert(.maskAlternate)
        case "ctrl": out.insert(.maskControl)
        default: break
        }
    }
    return out
}

func mouse(_ type: CGEventType, _ point: CGPoint, _ button: CGMouseButton, _ count: Int64) {
    let event = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: button)
    event?.setIntegerValueField(.mouseEventClickState, value: count)
    event?.post(tap: .cghidEventTap)
    usleep(20000)
}

func run(_ command: [String: Any]) -> [String: Any] {
    switch command["op"] as! String {
    case "tree":
        elements = []
        var nodes: [[String: Any]] = []
        guard let root = window() else { return ["nodes": nodes] }
        walk(root, -1, &nodes)
        return ["nodes": nodes, "window": frame(root)]
    case "press":
        let element = elements[command["node"] as! Int]
        return ["ok": AXUIElementPerformAction(element, "AXPress" as CFString) == .success]
    case "activate":
        NSRunningApplication(processIdentifier: pid)?.activate(options: [.activateAllWindows])
        if let root = window() { AXUIElementPerformAction(root, "AXRaise" as CFString) }
    case "active":
        return ["active": value(app, "AXFrontmost") as? Bool ?? false]
    case "key":
        let code = CGKeyCode(command["code"] as! Int)
        let held = flags(command["flags"] as? [String] ?? [])
        for down in [true, false] {
            let event = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down)
            event?.flags = held
            post(event, command["screen"] as? Bool ?? false)
        }
    case "text":
        for scalar in command["text"] as! String {
            var units = Array(String(scalar).utf16)
            for down in [true, false] {
                let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down)
                event?.flags = []
                event?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: &units)
                post(event, command["screen"] as? Bool ?? false)
            }
        }
    case "click":
        let point = CGPoint(x: command["x"] as! Double, y: command["y"] as! Double)
        let right = command["right"] as? Bool ?? false
        mouse(.mouseMoved, point, .left, 0)
        for n in 1...(command["count"] as? Int ?? 1) {
            mouse(right ? .rightMouseDown : .leftMouseDown, point, right ? .right : .left, Int64(n))
            mouse(right ? .rightMouseUp : .leftMouseUp, point, right ? .right : .left, Int64(n))
        }
    case "drag":
        let from = CGPoint(x: command["x"] as! Double, y: command["y"] as! Double)
        let to = CGPoint(x: command["to_x"] as! Double, y: command["to_y"] as! Double)
        mouse(.mouseMoved, from, .left, 0)
        mouse(.leftMouseDown, from, .left, 1)
        for n in 1...8 {
            let part = Double(n) / 8
            mouse(.leftMouseDragged, CGPoint(x: from.x + (to.x - from.x) * part, y: from.y + (to.y - from.y) * part), .left, 1)
        }
        mouse(.leftMouseUp, to, .left, 1)
    case "move":
        mouse(.mouseMoved, CGPoint(x: command["x"] as! Double, y: command["y"] as! Double), .left, 0)
    case "scroll":
        mouse(.mouseMoved, CGPoint(x: command["x"] as! Double, y: command["y"] as! Double), .left, 0)
        CGEvent(scrollWheelEvent2Source: source, units: .pixel, wheelCount: 1, wheel1: Int32(command["dy"] as! Int), wheel2: 0, wheel3: 0)?.post(tap: .cghidEventTap)
        usleep(60000)
    case "resize":
        var size = CGSize(width: command["w"] as! Double, height: command["h"] as! Double)
        var origin = CGPoint(x: 0, y: 30)
        guard let root = window() else { return ["ok": false] }
        AXUIElementSetAttributeValue(root, "AXPosition" as CFString, AXValueCreate(.cgPoint, &origin)!)
        AXUIElementSetAttributeValue(root, "AXSize" as CFString, AXValueCreate(.cgSize, &size)!)
        return ["window": frame(root)]
    case "buttons":
        // The window's own close, minimize and zoom buttons move together.
        guard let root = window(), let close = value(root, "AXCloseButton") else { return ["ok": false] }
        return ["frame": frame(close as! AXUIElement)]
    case "measure":
        // The width a label needs in the app's own font, at 14 points.
        let data = NSData(contentsOfFile: command["font"] as! String)!
        let made = CTFontManagerCreateFontDescriptorFromData(data)!
        let line = NSAttributedString(string: command["text"] as! String, attributes: [.font: CTFontCreateWithFontDescriptor(made, 14, nil)])
        return ["width": CTLineGetTypographicBounds(CTLineCreateWithAttributedString(line), nil, nil, nil)]
    case "windows":
        let list = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]
        return ["ids": list.filter { ($0["kCGWindowOwnerPID"] as? pid_t) == pid && ($0["kCGWindowLayer"] as? Int) == 0 && (($0["kCGWindowBounds"] as? [String: Any])?["Width"] as? Double ?? 0) >= 620 && (($0["kCGWindowBounds"] as? [String: Any])?["Height"] as? Double ?? 0) >= 300 }.map { $0["kCGWindowNumber"] as! Int }]
    case "screen":
        let bounds = CGDisplayBounds(CGMainDisplayID())
        return ["size": [bounds.width, bounds.height]]
    default:
        return ["error": "unknown"]
    }
    return ["ok": true]
}

while let line = readLine() {
    let command = try! JSONSerialization.jsonObject(with: Data(line.utf8)) as! [String: Any]
    let reply = try! JSONSerialization.data(withJSONObject: run(command))
    print(String(data: reply, encoding: .utf8)!)
    fflush(stdout)
}
