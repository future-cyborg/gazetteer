"""Internal implementation details. Private functions prefixed with _."""

import os
import json


def _load_config():
    """Load configuration from environment or defaults."""
    config_path = os.environ.get("GAZETTEER_CONFIG", ".gazetteer.config.json")
    if os.path.exists(config_path):
        with open(config_path) as f:
            return json.load(f)
    return {}


def _parse_args():
    """Parse command-line arguments."""
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--input", default=None)
    return parser.parse_args()


def _normalize_identifier(name):
    """Normalize an identifier to lowercase snake_case."""
    return name.lower().replace("-", "_")


def _compute_hash(data):
    """Compute a simple hash of data."""
    return hash(str(data))
