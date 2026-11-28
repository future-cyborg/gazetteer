// C++ sample fixture
#include <cmath>
#include <iostream>

class Vector2D {
public:
    double x, y;

    Vector2D(double x, double y) : x(x), y(y) {}

    double length() const {
        return std::sqrt(x * x + y * y);
    }
};

double dot_product(const Vector2D& a, const Vector2D& b) {
    return a.x * b.x + a.y * b.y;
}

int main() {
    Vector2D v(3.0, 4.0);
    std::cout << v.length() << std::endl;
    return 0;
}
