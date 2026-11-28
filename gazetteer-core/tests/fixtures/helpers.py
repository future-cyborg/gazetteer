"""Helper functions. Lightly referenced."""

import time


def log_message(level, message=""):
    """Log a message with a level prefix."""
    print(f"[{level}] {message}")


def retry(func, attempts=3):
    """Retry a function up to N times."""
    for i in range(attempts):
        try:
            return func()
        except Exception as e:
            if i == attempts - 1:
                raise
            time.sleep(0.1)


def format_duration(seconds):
    """Format a duration in seconds as a human-readable string."""
    if seconds < 60:
        return f"{seconds:.1f}s"
    return f"{seconds / 60:.1f}m"
