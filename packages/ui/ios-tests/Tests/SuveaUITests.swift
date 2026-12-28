import XCTest

/// Uses the finished app the way a person would. Simulators have no camera, so
/// reading a real QR code is not covered.
final class SuveaUITests: XCTestCase {
    private let app = XCUIApplication(bundleIdentifier: "dev.suvea.app")
    private let system = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    /// Windows of iOS can take half a minute to open in a busy simulator.
    private let patience: TimeInterval = 60

    override func setUp() {
        continueAfterFailure = false
        app.launchArguments = ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
    }

    override func tearDown() {
        picture("end")
        let tree = XCTAttachment(string: app.debugDescription)
        tree.name = "elements"
        tree.lifetime = .keepAlways
        add(tree)
    }

    /// Enter a day, export it, save it to Files, and choose that file again.
    func test1ExportAndImport() {
        XCTAssertTrue(button("Skip").waitForExistence(timeout: 60), "first start")
        picture("first start")
        for _ in 1...3 {
            press(button("Continue"))
        }
        // iOS does not count buttons that open a window, or that stay pressed,
        // as plain buttons.
        press(any("Choose a date"))
        picture("date")
        let today = DateFormatter()
        today.locale = Locale(identifier: "en_US_POSIX")
        today.dateFormat = "EEE d MMM"
        press(any(today.string(from: Date())))
        press(button("Show my cycle"))

        openData()
        press(button("Export"))
        picture("export")
        press(button("Export"))
        let save = any("Save to Files")
        if !save.waitForExistence(timeout: 15) {
            app.swipeUp()
        }
        picture("share window")
        press(save)

        let saveHere = app.buttons["Save"].firstMatch
        XCTAssertTrue(saveHere.waitForExistence(timeout: 2 * patience), "saving in Files")
        if !saveHere.isEnabled {
            press(any("On My i"))
        }
        picture("save to files")
        press(saveHere)
        XCTAssertTrue(any("File exported.").waitForExistence(timeout: patience), "message after the export")
        picture("exported")
        press(button("Close"))

        press(button("Import"))
        press(button("Choose file"))
        let menu = app.buttons["Choose File"].firstMatch
        let file = any("Suvea export 20")
        if !file.waitForExistence(timeout: 10), menu.exists {
            press(menu)
        }
        // The window opens with the files used last, which can be empty.
        if !file.waitForExistence(timeout: 5) {
            picture("last files")
            let here = app.cells
                .matching(NSPredicate(format: "label BEGINSWITH 'On My i'")).firstMatch
            let browse = app.buttons["Browse"].firstMatch
            if !here.waitForExistence(timeout: 5), browse.exists {
                press(browse)
            }
            if !file.waitForExistence(timeout: 5) {
                press(here)
            }
        }
        picture("choose file")
        press(file)
        let open = app.buttons["Open"].firstMatch
        if open.waitForExistence(timeout: 3), open.isHittable {
            open.tap()
        }
        XCTAssertTrue(
            any("Ready to import 1 day (0 new)").waitForExistence(timeout: patience), "preview")
        picture("preview")
        press(button("Import"))
        XCTAssertTrue(
            any("Imported 1 day (0 new)").waitForExistence(timeout: patience), "message after the import")
        picture("imported")
    }

    /// The question for the camera, and what follows without one.
    func test2ScanAsksForTheCamera() {
        askForTheCamera("only to scan the pairing QR code")
        let allow = system.alerts.buttons
            .matching(NSPredicate(format: "label == 'Allow' OR label == 'OK'")).firstMatch
        press(allow)
        XCTAssertTrue(
            any("The camera is not available").waitForExistence(timeout: patience), "no camera")
        picture("no camera")
        let code = app.textFields.firstMatch
        if code.exists, code.isHittable {
            code.tap()
            sleep(2)
            picture("keyboard")
        }
    }

    /// Phones stay upright, tablets turn.
    func test3Turning() {
        XCTAssertTrue(app.webViews.firstMatch.waitForExistence(timeout: 60))
        addTeardownBlock { XCUIDevice.shared.orientation = .portrait }
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(2)
        picture("turned")
        let size = app.webViews.firstMatch.frame.size
        if UIDevice.current.userInterfaceIdiom == .phone {
            XCTAssertGreaterThan(size.height, size.width)
        } else {
            XCTAssertGreaterThan(size.width, size.height)
        }
    }

    /// The clock lies on top of the page and has to stay readable.
    func test4DarkStyle() {
        openSettings()
        press(tile("Midnight"))
        sleep(2)
        picture("midnight")
        press(tile("Aurora"))
        sleep(2)
        picture("aurora")
    }

    /// Run by itself after the app was installed a second time.
    func testEntryIsThereAfterUpdate() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["AFTER_UPDATE"] == "1")
        openData()
        XCTAssertTrue(any("1 day").waitForExistence(timeout: patience), "the entry")
        XCTAssertTrue(any("Logged so far").exists)
        picture("after the update")
    }

    /// Run by itself on a phone set to German.
    func testGermanCameraQuestion() throws {
        try XCTSkipUnless(Locale.preferredLanguages.first?.hasPrefix("de") == true)
        askForTheCamera("um beim Verbinden deiner Geräte den QR-Code zu scannen")
    }

    // MARK: Helpers

    private func askForTheCamera(_ expected: String) {
        openSettings()
        press(button("Devices"))
        press(button("Enter code"))
        picture("enter code")
        press(button("Scan QR code"))
        let reason = system.descendants(matching: .any)
            .matching(NSPredicate(format: "label CONTAINS %@", expected)).firstMatch
        XCTAssertTrue(reason.waitForExistence(timeout: patience), "question for the camera")
        picture("camera question")
    }

    private func openSettings() {
        let settings = button("Settings")
        if !settings.waitForExistence(timeout: 30) {
            press(button("Skip"))
        }
        press(settings)
    }

    private func openData() {
        openSettings()
        press(button("Your data"))
    }

    /// The last button that starts with this text: windows lie on top.
    private func button(_ text: String) -> XCUIElement {
        let found = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", text))
        let count = found.count
        return count > 1 ? found.element(boundBy: count - 1) : found.firstMatch
    }

    /// Exactly this text: the switch below the styles mentions Midnight too.
    private func tile(_ text: String) -> XCUIElement {
        app.descendants(matching: .any)
            .matching(NSPredicate(format: "label == %@", text)).firstMatch
    }

    private func any(_ texts: String...) -> XCUIElement {
        let choices = texts.map { NSPredicate(format: "label CONTAINS[c] %@", $0) }
        return app.descendants(matching: .any)
            .matching(NSCompoundPredicate(orPredicateWithSubpredicates: choices)).firstMatch
    }

    private func press(_ element: XCUIElement, line: UInt = #line) {
        XCTAssertTrue(element.waitForExistence(timeout: patience), "\(element)", line: line)
        for _ in 0..<4 where !element.isHittable {
            app.swipeUp()
        }
        element.tap()
        usleep(700_000)
    }

    private func picture(_ name: String) {
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }
}
