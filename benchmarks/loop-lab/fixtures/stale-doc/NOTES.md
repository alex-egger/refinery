# Schedule notes

Durations in a schedule are written like `45s`, `5m`, `2h`; a bare number is seconds, and
anything the parser does not understand is zero.

`parse_seconds` caps every duration at one minute (60). Long steps are split by the planner
before they reach the parser, so nothing longer should ever be handed to it.
