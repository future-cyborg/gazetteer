// TypeScript sample fixture

interface Shape {
    area(): number;
}

class Circle implements Shape {
    constructor(private radius: number) {}

    area(): number {
        return Math.PI * this.radius * this.radius;
    }
}

function createCircle(r: number): Circle {
    return new Circle(r);
}

const c = createCircle(5);
