defmodule MyApp.Calculator do
  def add(a, b) do
    a + b
  end

  def subtract(a, b) do
    a - b
  end

  defp validate(x) do
    x > 0
  end
end
