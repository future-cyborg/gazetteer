type point = { x : int; y : int }

module type Shape = sig
  val area : point -> int
end
