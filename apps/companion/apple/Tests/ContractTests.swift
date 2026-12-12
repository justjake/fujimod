import XCTest

@testable import FujiMod

final class ContractTests: XCTestCase {
  private struct Step: Decodable {
    let input: Input?
    let tap: [Int]?
    let effects: [FujiMod.Operation]
    let primary: String
    let enabled: Bool?
    let menu: [[String]]?
    let tab: Screen?
    let issue: String?
    let receipt: String?
  }

  func testSharedReceiverContract() throws {
    let file = try XCTUnwrap(
      Bundle(for: Self.self).url(forResource: "receiver", withExtension: "json"))
    let steps = try JSONDecoder().decode([Step].self, from: Data(contentsOf: file))
    XCTAssertFalse(steps.isEmpty)
    let core = AppCore()
    var previous: AppView?
    for (index, step) in steps.enumerated() {
      let event: Input
      if let tap = step.tap {
        let section = try XCTUnwrap(previous?.settings[tap[0]])
        let control = section.controls[tap[1]]
        XCTAssertTrue(control.enabled)
        event = .invoke(action: control.action)
      } else {
        event = try XCTUnwrap(step.input)
      }
      let frame = core.dispatch(event, previous: previous)
      let view = frame.view
      let note = "Step \(index)"
      XCTAssertEqual(view.destinations.map(\.id), [.camera, .photos, .settings, .recipes], note)
      XCTAssertEqual(frame.effects, step.effects, note)
      XCTAssertEqual(view.primary.action, step.primary, note)
      XCTAssertEqual(view.primary.enabled, step.enabled ?? true, note)
      XCTAssertEqual(view.issue, step.issue, note)
      if let tab = step.tab { XCTAssertEqual(view.tab, tab, note) }
      if let menu = step.menu {
        XCTAssertEqual(view.settings.map { $0.controls.map(\.action) }, menu, note)
      }
      if let receipt = step.receipt { XCTAssertEqual(view.history.map(\.id), [receipt], note) }
      previous = view
    }
  }
}
