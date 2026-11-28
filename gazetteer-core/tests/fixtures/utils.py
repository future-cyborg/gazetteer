"""Utility functions. Heavily referenced by other modules."""


def calculate_score(data):
    """Compute a numeric score from input data."""
    if not data:
        return 0.0
    total = sum(item.get("value", 0) for item in data)
    return total / len(data)


def format_output(score):
    """Format a score for display."""
    return f"score={score:.4f}"


def validate_input(raw):
    """Validate and normalize raw input."""
    if raw is None:
        raise ValueError("input cannot be None")
    if isinstance(raw, list):
        return raw
    return [raw]


def normalize_path(path):
    """Normalize a file path."""
    return path.strip().rstrip("/")


def merge_results(a, b):
    """Merge two result lists."""
    return list(a) + list(b)
