import Foundation

class Calculator {
    func add(_ a: Int, _ b: Int) -> Int {
        return a + b
    }

    func subtract(_ a: Int, _ b: Int) -> Int {
        return a - b
    }

    private func validate(_ x: Int) -> Bool {
        return x > 0
    }
}

struct Point {
    var x: Double
    var y: Double
}
