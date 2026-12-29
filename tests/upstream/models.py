# SPDX-FileCopyrightText: 2026 robot-rust contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""Compare the two parsers' shared data model. No fixture code runs here."""

from itertools import zip_longest

from robot.api import get_model, get_resource_model


def kind(node):
    return type(node).__name__


def fixture(row):
    if not row.name or row.name.upper() == "NONE":
        return False
    return [row.lineno, row.name, list(row.args)]


def step(row):
    line = row.lineno
    match kind(row):
        case "KeywordCall":
            assign = [s.rstrip("=").rstrip() for s in row.assign]
            return [line, "call", assign, row.keyword, list(row.args)]
        case "TemplateArguments":
            return [line, "row", list(row.args)]
        case "Return":
            return [line, "return", list(row.values)]
        case "Var":
            return [line, "var", row.name, list(row.value), row.scope, row.separator]
        case "While":
            return [
                line,
                "while",
                row.condition,
                row.limit,
                row.on_limit,
                row.on_limit_message,
                [step(r) for r in row.body],
            ]
        case "Group":
            return [line, "group", row.name, [step(r) for r in row.body]]
        case "Break" | "Continue":
            return [line, kind(row).lower()]
        case "Try":
            branches = []
            while row:
                branches.append(
                    [
                        row.type,
                        list(row.patterns or ()),
                        row.pattern_type,
                        row.assign,
                        [step(r) for r in row.body],
                    ]
                )
                row = row.next
            return [line, "try", branches]
        case "For":
            return [
                line,
                "for",
                list(row.assign),
                row.flavor or "",
                list(row.values),
                {
                    k: getattr(row, k)
                    for k in ("start", "mode", "fill")
                    if getattr(row, k) is not None
                },
                [step(r) for r in row.body],
            ]
        case "If":
            assign = [s.rstrip("=").rstrip() for s in row.assign]
            branches = []
            while row:
                label = "IF" if row.type == "INLINE IF" else row.type
                branches.append([label, row.condition, [step(r) for r in row.body]])
                row = row.orelse
            return [line, "if", assign, branches]
        case _:
            # Keep control structures without a native equivalent visible.
            return [line, kind(row)]


def definition(node):
    keyword = kind(node) == "Keyword"
    result = dict(
        line=node.lineno,
        name=node.name,
        doc=None,
        tags=[] if keyword else None,
        setup=None,
        teardown=None,
        timeout=None,
        body=[],
    )
    if keyword:
        result.update(arguments=[], **{"return": []})
    else:
        result["template"] = None
    for row in node.body:
        match kind(row):
            case "Arguments" | "Tags" | "ReturnSetting":
                result[row.type.lower()] = list(row.values)
            case "Documentation":
                result["doc"] = row.value
            case "Setup" | "Teardown":
                result[row.type.lower()] = fixture(row)
            case "Template":
                result["template"] = row.value or "NONE"
            case "Timeout":
                result["timeout"] = row.value
            case _:
                result["body"].append(step(row))
    return result


def project(model):
    result = dict(
        imports=[],
        variables=[],
        tests=[],
        keywords=[],
        name=None,
        doc=None,
        metadata=[],
        suite_setup=None,
        suite_teardown=None,
        test_setup=None,
        test_teardown=None,
        template=None,
        timeout=None,
        test_tags=[],
        default_tags=[],
        keyword_tags=[],
    )
    for section in model.sections:
        for row in section.body:
            match kind(row):
                case "TestCase" | "Keyword":
                    key = "tests" if kind(row) == "TestCase" else "keywords"
                    result[key].append(definition(row))
                case "Variable":
                    result["variables"].append([row.lineno, row.name, list(row.value)])
                case "LibraryImport":
                    result["imports"].append(
                        [row.lineno, kind(row), row.name, list(row.args), row.alias]
                    )
                case "ResourceImport" | "VariablesImport":
                    result["imports"].append([row.lineno, kind(row), row.name])
                case "SuiteSetup" | "SuiteTeardown" | "TestSetup" | "TestTeardown":
                    result[row.type.lower().replace(" ", "_")] = fixture(row)
                case "TestTags" | "DefaultTags" | "KeywordTags":
                    result[row.type.lower().replace(" ", "_")].extend(row.values)
                case "SuiteName":
                    result["name"] = row.value
                case "Documentation":
                    result["doc"] = row.value
                case "Metadata":
                    result["metadata"].append([row.name, row.value])
                case "TestTemplate" | "TestTimeout":
                    result[row.type.lower().split()[-1]] = row.value
                case _:
                    # Config, invalid and comment sections have no shared fields.
                    pass
    return result


def differences(expected, actual):
    # Compare every item in order, even after the first mismatch.
    for field in expected:
        left, right = expected[field], actual[field]
        if left == right:
            continue
        if field not in ("tests", "keywords"):
            yield field, left, right
            continue
        for n, (a, b) in enumerate(zip_longest(left, right)):
            if a is None or b is None:
                yield f"{field}[{n}]", a, b
            else:
                for key in a:
                    if a[key] != b[key]:
                        yield f"{field}[{n}].{key}", a[key], b[key]


def compare(path, probe):
    # One deliberately non-UTF8 upstream file cannot be a text model.
    try:
        path.read_text(encoding="utf-8")
    except UnicodeDecodeError:
        return None, "excluded", "non-UTF8 data", []
    parse = get_resource_model if path.suffix == ".resource" else get_model
    model = parse(path, curdir=str(path.parent), data_only=True)
    expected = project(model)
    if not any(expected.values()):
        return model, "excluded", "no shared model fields", []
    actual = probe("model", str(path))
    delta = list(differences(expected, actual))
    if not delta:
        return model, "pass", "", []
    fields = sorted({key.split("[")[0] for key, _, _ in delta})
    details = [
        {"field": k, "expected": repr(a)[:350], "actual": repr(b)[:350]} for k, a, b in delta
    ]
    return model, "fail", ", ".join(fields), details
