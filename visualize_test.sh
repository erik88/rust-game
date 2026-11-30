#!/bin/bash
# Visualize a specific test by name
#
# Usage: ./visualize_test.sh test_name
#
# Example: ./visualize_test.sh test_downward_platform_stays_inactive_while_player_on_solid_ground

if [ -z "$1" ]; then
    echo "Usage: $0 <test_name>"
    echo ""
    echo "Available tests in game_tests:"
    cargo test --test game_tests -- --list 2>/dev/null | sed -n 's/: test$//p' | sed 's/^/  - /'
    echo ""
    echo "Or run all tests:"
    echo "  $0 all"
    exit 1
fi

if [ "$1" = "all" ]; then
    echo "Running all tests with visualization..."
    VISUALIZE_TEST=1 cargo test --test game_tests -- --test-threads=1 --nocapture
else
    echo "Running test: $1"
    VISUALIZE_TEST=1 cargo test "$1" -- --nocapture
fi
