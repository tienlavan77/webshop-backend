#!/usr/bin/env python3
"""Generate a route-exact OpenAPI inventory and typed request schemas from mounted Webshop modules.
Response aggregates and allow-listed Value payloads stay explicitly generic until typed DTO coverage expands.
"""
import argparse
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parent.parent
FILES = ["accounts/mod.rs", "cms/mod.rs", "taxonomy/mod.rs", "media/mod.rs", "seo/mod.rs", "settings/mod.rs",
         "comments/mod.rs", "catalog/api.rs", "catalog/content_api.rs", "attributes/mod.rs", "orders/mod.rs",
         "migration_api/mod.rs", "auth/mod.rs", "health/mod.rs"]


def balanced(text, start):
    """Read a complete route argument list while respecting Rust quoted path strings."""
    depth, quote, escape = 1, False, False
    for index in range(start, len(text)):
        char = text[index]
        if quote:
            if escape:
                escape = False
            elif char == "\\":
                escape = True
            elif char == '"':
                quote = False
        elif char == '"':
            quote = True
        elif char == '(':
            depth += 1
        elif char == ')':
            depth -= 1
            if depth == 0:
                return text[start:index]
    raise ValueError("Unbalanced route declaration")


def schema(kind, namespace, definitions):
    """Represent JSON field types without conflating optional fields, arrays, decimals or ID strings."""
    kind = kind.strip()
    if kind.startswith("Option<"):
        return {**schema(kind[7:-1], namespace, definitions), "nullable": True}
    if kind.startswith("Vec<"):
        return {"type": "array", "items": schema(kind[4:-1], namespace, definitions)}
    if kind in ("String", "str"):
        return {"type": "string"}
    if kind == "bool":
        return {"type": "boolean"}
    if re.fullmatch(r"[ui](?:8|16|32|64|size)", kind):
        return {"type": "integer", "format": "int64", **({"minimum": 0} if kind.startswith("u") else {})}
    if kind == "Value":
        return {"description": "JSON value; endpoint-specific allow-list and size limits apply"}
    reference = namespace + "_" + kind
    if reference in definitions:
        return {"$ref": "#/components/schemas/" + reference}
    return {"type": "object", "description": "See endpoint domain contract"}


def generate():
    """Inventory only modules mounted by the profile router; legacy platform/inventory routes are excluded."""
    definitions = {}
    for namespace in ["accounts", "cms", "taxonomy", "media", "seo", "settings", "comments", "catalog", "attributes", "orders", "auth"]:
        for file in sorted((ROOT / "src/modules" / namespace).glob("*.rs")):
            text = file.read_text()
            for match in re.finditer(r"pub struct (\w+)\s*\{([^}]+)\}", text, re.S):
                fields = re.findall(r"pub (\w+):\s*([^,\n]+)", match[2])
                if fields:
                    definitions[namespace + "_" + match[1]] = (namespace, fields)
    schemas = {}
    for name, (namespace, fields) in definitions.items():
        props = {field: schema(kind, namespace, definitions) for field, kind in fields}
        for field, value in props.items():
            if "password" in field:
                value["writeOnly"] = True
        required = [field for field, kind in fields if not kind.strip().startswith("Option<")]
        schemas[name] = {"type": "object", "properties": props, "additionalProperties": False, **({"required": required} if required else {})}
    paths = {}
    for relative in FILES:
        file = ROOT / "src/modules" / relative
        text = file.read_text()
        namespace = relative.split('/')[0]
        for match in re.finditer(r"\.route\s*\(", text):
            args = balanced(text, match.end())
            path_match = re.match(r'\s*"([^"]+)"', args)
            if not path_match:
                raise ValueError("Route path is not a static string")
            path = path_match[1]
            if path.startswith("/api/debug/"):
                continue
            for method, target in re.findall(r"\b(get|post|put|patch|delete)\(\s*([\w:]+)\s*\)", args):
                handler = target.split('::')[-1]
                handler_file = file
                if target.startswith("handler::"):
                    handler_file = file.parent / "handler.rs"
                source = handler_file.read_text()
                function = re.search(r"(?:pub )?async fn " + re.escape(handler) + r"\((.*?)\)\s*->", source, re.S)
                signature = function[1] if function else ""
                requires_auth = path.startswith(("/api/admin/", "/api/me")) or (namespace == "comments" and method != "get")
                response = {"description": "Domain response; IDs and exact decimal amounts are serialized as strings", "content": {"application/json": {"schema": {}}}}
                operation = {"operationId": namespace + "_" + handler, "tags": [namespace],
                             "summary": handler.replace('_', ' '), "security": [{"bearerAuth": []}] if requires_auth else [],
                             "x-profiles": ["shop"] if namespace in ("catalog", "attributes", "orders") or "/products/" in path else ["blog", "shop"],
                             "responses": {"200": response, "400": {"description": "Invalid input"}, "401": {"description": "Authentication required"},
                                           "403": {"description": "Permission denied"}, "404": {"description": "Resource not found or not visible"},
                                           "409": {"description": "Conflict, stale version, relation or business rule violation"}}}
                function_start = re.search(r"(?:pub )?async fn " + re.escape(handler) + r"\(", source)
                if function_start:
                    implementation = source[function_start.start():].split("\n///", 1)[0]
                    permission = re.search(r'permission\([\s\S]{0,180}?"([a-z][a-z_.]+)"', implementation)
                    if permission:
                        operation["x-permission"] = permission[1]
                if method == "post":
                    operation["responses"]["201"] = response
                if method == "delete":
                    operation["responses"]["204"] = {"description": "Operation completed without a response body"}
                params = [{"name": name, "in": "path", "required": True, "schema": {"type": "string"}} for name in re.findall(r"\{(\w+)\}", path)]
                query = re.search(r"Query<(\w+)>", signature)
                if query:
                    query_namespace = "accounts" if query[1] == "Pagination" else namespace
                    _, fields = definitions.get(query_namespace + "_" + query[1], (query_namespace, []))
                    for name, kind in fields:
                        parameter = schema(kind, query_namespace, definitions)
                        parameter.pop("nullable", None)
                        if name in ("page", "per_page"):
                            parameter["minimum"] = 1
                            if name == "per_page":
                                parameter["maximum"] = 100
                        params.append({"name": name, "in": "query", "schema": parameter})
                if params:
                    operation["parameters"] = params
                request = re.search(r"(?:Payload|Json)<(\w+)>", signature)
                if request:
                    operation["requestBody"] = {"required": True, "content": {"application/json": {"schema": schema(request[1], namespace, definitions)}}}
                if namespace == "catalog" and relative.endswith("content_api.rs") and request:
                    operation["requestBody"]["content"]["application/json"]["schema"] = schema(request[1], "cms" if request[1] == "WriteContent" else "catalog", definitions)
                if "Multipart" in signature:
                    operation["requestBody"] = {"required": True, "content": {"multipart/form-data": {"schema": {"type": "object", "required": ["file"], "properties": {"file": {"type": "string", "format": "binary"}, "title": {"type": "string", "maxLength": 255}, "alt": {"type": "string"}}}}}}
                entry = paths.setdefault(path, {})
                if method in entry:
                    raise ValueError(f"Duplicate {method} {path}")
                entry[method] = operation
    def references(value):
        """Collect reachable request schemas without publishing internal database model contracts."""
        if isinstance(value, dict):
            for key, item in value.items():
                if key == "$ref" and item.startswith("#/components/schemas/"):
                    yield item.rsplit("/", 1)[1]
                else:
                    yield from references(item)
        elif isinstance(value, list):
            for item in value:
                yield from references(item)
    pending = list(references(paths))
    used = set()
    while pending:
        name = pending.pop()
        if name not in used and name in schemas:
            used.add(name)
            pending.extend(references(schemas[name]))
    schemas = {name: value for name, value in schemas.items() if name in used}
    return {"openapi": "3.0.3", "info": {"title": "Webshop HTTP API", "version": "development",
            "description": "Mounted route inventory and typed request contracts. Aggregate responses and dynamic allow-listed patch objects are intentionally generic; this document does not claim complete response-schema coverage. See docs/api-crud-implementation.md."},
            "servers": [{"url": "/"}], "components": {"securitySchemes": {"bearerAuth": {"type": "http", "scheme": "bearer", "bearerFormat": "JWT"}}, "schemas": schemas}, "paths": paths}


def main():
    """Write the compiled OpenAPI file or reject drift before CI/build publication."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    output = ROOT / "src/server/openapi.json"
    contents = json.dumps(generate(), indent=2, ensure_ascii=False) + "\n"
    if args.check:
        if output.read_text() != contents:
            raise SystemExit("OpenAPI route/request inventory is stale; run python3 scripts/api_contract.py")
    else:
        output.write_text(contents)
    data = json.loads(contents)
    print(f"Verified {len(data['paths'])} paths and {sum(len(methods) for methods in data['paths'].values())} operations")


if __name__ == "__main__":
    main()
