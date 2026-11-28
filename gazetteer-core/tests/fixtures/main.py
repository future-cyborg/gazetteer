"""Entry point. References symbols from utils.py, helpers.py, and _internal.py."""

from utils import calculate_score, format_output, validate_input
from helpers import log_message, retry
from _internal import _load_config, _parse_args


def main():
    config = _load_config()
    args = _parse_args()
    data = validate_input(args.input)
    score = calculate_score(data)
    result = format_output(score)
    log_message("done", result)
    return result


def run_pipeline(items):
    results = []
    for item in items:
        validated = validate_input(item)
        score = calculate_score(validated)
        results.append(format_output(score))
    return results


class Application:
    def __init__(self, config):
        self.config = config

    def start(self):
        return main()

    def stop(self):
        log_message("stopping")
