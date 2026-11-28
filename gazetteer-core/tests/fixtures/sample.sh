#!/bin/bash
# Bash sample fixture

function greet() {
    local name="$1"
    echo "Hello, $name"
}

function add_numbers() {
    local a="$1"
    local b="$2"
    echo $((a + b))
}

greet "world"
add_numbers 3 4
