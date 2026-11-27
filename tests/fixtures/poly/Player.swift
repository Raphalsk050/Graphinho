import Foundation
import UIKit

/// A drawable thing.
protocol Drawable: AnyObject {
    func draw(in ctx: Context)
    var size: Int { get }
}

/// The player.
public class Player: Entity, Drawable {
    private let engine: Engine
    var score: Int = 0
    static let maxLives = 3

    init(engine: Engine) {
        self.engine = engine
        super.init()
    }

    func draw(in ctx: Context) {
        engine.render(self)
        helper(score)
    }

    private func reset() { self.score = 0 }
}

struct Point { var x: Double; var y: Double }
enum Mode { case fast, slow; case custom(Int) }
extension Player {
    func boost() { reset() }
}
typealias Id = Int
func helper(_ n: Int) -> Int { return n + Player.maxLives }
let limit = 10

final class PlayerTests: XCTestCase {
    func testBoost() { Player(engine: Engine()).boost() }
}
