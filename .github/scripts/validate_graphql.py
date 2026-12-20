"""Validate GraphQL documents against GitHub's public schema.

The query only runs on a machine with an authenticated `gh`, so CI checks it
statically instead: every field, argument and fragment must exist in the schema.

Usage: validate_graphql.py SCHEMA QUERY...
"""

import sys

import graphql


def main() -> int:
    schema_path, *queries = sys.argv[1:]
    with open(schema_path) as f:
        # GitHub's published schema trips graphql-core's own schema checks
        # (deprecated interface fields), which say nothing about our queries.
        schema = graphql.build_schema(f.read(), assume_valid=True)
    failed = False
    for path in queries:
        with open(path) as f:
            errors = graphql.validate(schema, graphql.parse(f.read()))
        for err in errors:
            failed = True
            print(f"{path}: {err.message} {err.locations}")
        if not errors:
            print(f"{path}: ok")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
