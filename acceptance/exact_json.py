"""JSON protocol numbers as integer ratios, preserving received lexemes."""
from fractions import Fraction
import json


class Token(Fraction):
    def __new__(cls, raw):
        value = super().__new__(cls, raw)
        value.raw = raw
        return value


def invalid(token):
    raise ValueError(token)


def loads(data):
    return json.loads(data, parse_float=Token, parse_constant=invalid)


def number(value):
    if isinstance(value, Token):
        return value.raw
    d = value.denominator
    places = 0
    while d % 2 == 0 or d % 5 == 0:
        if d % 2 == 0:
            d //= 2
        if d % 5 == 0:
            d //= 5
        places += 1
    if d != 1:
        raise ValueError("non-terminating decimal")
    if not places:
        return str(value.numerator)
    n = abs(value.numerator) * 10 ** places // value.denominator
    whole, fraction = divmod(n, 10 ** places)
    sign = "-" if value < 0 else ""
    return f"{sign}{whole}.{fraction:0{places}d}"


def dumps(value, *, separators=(", ", ": "), indent=None, default=None):
    comma, colon = separators

    def encode(x, depth):
        if isinstance(x, Fraction):
            if default is str and not isinstance(x, Token):
                return json.dumps(str(x))
            return number(x)
        if isinstance(x, (tuple, list, dict)):
            if isinstance(x, dict):
                left, right = "{", "}"
                fields = [json.dumps(k) + colon + encode(v, depth+1) for k, v in x.items()]
            else:
                left, right = "[", "]"
                fields = [encode(v, depth+1) for v in x]
            if not fields or indent is None:
                return left + comma.join(fields) + right
            prefix = "\n" + " " * (depth*indent)
            pad = prefix + " " * indent
            return left + pad + ("," + pad).join(fields) + prefix + right
        if x is None or type(x) in (str, bool, int):
            return json.dumps(x)
        raise TypeError(type(x).__name__)

    return encode(value, 0)
