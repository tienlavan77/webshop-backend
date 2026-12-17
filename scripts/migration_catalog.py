#!/usr/bin/env python3
"""Build reviewed MariaDB DDL checkpoints in a disposable schema; never touch site data."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import uuid


def split_sql(text, delimiter):
    """Split only outside SQL quotes, comments and nested parentheses; fail on unsupported syntax."""
    result, current, quote, depth, index = [], [], None, 0, 0
    while index < len(text):
        char = text[index]
        if quote:
            current.append(char)
            if char == "\\" and quote != "`" and index + 1 < len(text):
                index += 1
                current.append(text[index])
            elif char == quote:
                if index + 1 < len(text) and text[index + 1] == quote:
                    index += 1
                    current.append(text[index])
                else:
                    quote = None
        elif text[index:index + 2] == "--":
            end = text.find("\n", index)
            index = len(text) if end == -1 else end
            current.append("\n")
        elif char in "'\"`":
            quote = char
            current.append(char)
        elif char == "(":
            depth += 1
            current.append(char)
        elif char == ")":
            depth -= 1
            current.append(char)
        elif char == delimiter and depth == 0:
            if "".join(current).strip():
                result.append("".join(current).strip())
            current = []
        else:
            current.append(char)
        index += 1
    if quote or depth:
        raise ValueError("Unbalanced SQL")
    if "".join(current).strip():
        result.append("".join(current).strip())
    return result


def steps(sql, version):
    """Expand known CREATE/ALTER syntax and explicitly reviewed repeatable seed statements."""
    output = []
    data_block = None
    for statement in split_sql(sql, ";"):
        if version == 20261215004300 and statement == "START TRANSACTION":
            data_block = [statement]
            continue
        if data_block is not None:
            data_block.append(statement)
            if statement == "COMMIT":
                output.append((None, ";\n".join(data_block) + ";", True))
                data_block = None
            continue
        match = re.fullmatch(r"ALTER TABLE ([a-z_]+)\s+(.+)", statement, re.S)
        if match:
            table, operations = match.groups()
            for operation in split_sql(operations, ","):
                if not re.match(r"(?:ADD (?:COLUMN|CONSTRAINT|UNIQUE KEY|KEY)|DROP INDEX|DROP FOREIGN KEY|MODIFY(?: COLUMN)?)\s", operation):
                    raise ValueError(f"Review unsafe ALTER: {operation}")
                output.append((table, f"ALTER TABLE {table} {operation}", False))
        elif match := re.match(r"CREATE TABLE ([a-z_]+)\s*\(", statement):
            output.append((match[1], statement, False))
        elif statement == "SELECT 1":
            output.append((None, statement, True))
        elif version == 20261215004400 and statement.startswith("UPDATE product_attributes"):
            # This data normalization is reviewed and idempotent: it only fills
            # missing child descriptions and never changes an existing value.
            output.append((None, statement, True))
        elif version in (20261126000200, 20261212000200) and statement.startswith("INSERT INTO ") and "ON DUPLICATE KEY UPDATE" in statement:
            # These exact scripts seed roles/permissions with conflict updates that preserve business values.
            output.append((None, statement, True))
        else:
            raise ValueError(f"No reviewed replay policy for migration {version}: {statement[:60]}")
    if data_block is not None:
        raise ValueError("Unclosed reviewed data transaction")
    return output


def main():
    """Generate deterministic, checksum-bound checkpoints using an explicit disposable socket."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--socket", required=True)
    parser.add_argument("--output", default="migration-history/schema-checkpoints.json")
    args = parser.parse_args()
    if not args.socket.startswith("/tmp/webshop-install-db-"):
        raise SystemExit("Refusing non-disposable database socket")
    database = "catalog_" + uuid.uuid4().hex
    command = ["mariadb", "--no-defaults", "--socket=" + args.socket, "--user=root", "--batch", "--skip-column-names", "--raw"]

    def query(sql, schema=True):
        """Execute a statement only in the generated reference schema."""
        return subprocess.check_output(command + ([database] if schema else []), input=sql, text=True).strip()

    def schema(table):
        """Read full canonical CREATE TABLE, excluding only the mutable auto-increment counter."""
        exists = query(f"SELECT COUNT(*) FROM information_schema.tables WHERE table_schema=DATABASE() AND table_name='{table}'")
        if exists == "0":
            return None
        create = query(f"SHOW CREATE TABLE `{table}`").split("\t", 1)[1]
        return re.sub(r" AUTO_INCREMENT=\d+", "", create)

    plans = {}
    query(f"CREATE DATABASE `{database}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci", False)
    try:
        for path in sorted(Path("migrations").glob("*.up.sql")):
            version = int(path.name.split("_")[0])
            sql = path.read_text()
            plan = {"checksum": hashlib.sha384(path.read_bytes()).hexdigest(), "steps": []}
            for table, statement, repeatable in steps(sql, version):
                before = schema(table) if table else None
                query(statement)
                after = schema(table) if table else None
                plan["steps"].append({"table": table, "sql": statement, "before": before, "after": after, "repeatable": repeatable})
            plans[str(version)] = plan
        Path(args.output).write_text(json.dumps(plans, ensure_ascii=False, indent=2) + "\n")
        print(f"Generated {len(plans)} migration plans at {args.output}")
    finally:
        query(f"DROP DATABASE `{database}`", False)


if __name__ == "__main__":
    main()
