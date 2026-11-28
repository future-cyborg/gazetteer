#!/usr/bin/env bash
# Bash sample fixture (.bash extension)

function build_project() {
    local target="$1"
    echo "Building $target"
}

function clean_project() {
    rm -rf build/
}

build_project "all"
clean_project
