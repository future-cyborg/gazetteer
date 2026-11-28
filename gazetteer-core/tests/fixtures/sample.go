// Go sample fixture
package main

import "fmt"

type Rectangle struct {
	Width  float64
	Height float64
}

func (r Rectangle) Area() float64 {
	return r.Width * r.Height
}

func NewRectangle(w, h float64) Rectangle {
	return Rectangle{Width: w, Height: h}
}

func main() {
	r := NewRectangle(3.0, 4.0)
	fmt.Println(r.Area())
}
