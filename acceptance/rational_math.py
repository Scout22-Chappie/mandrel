"""Development generator trigonometry on a 256-bit fractional grid."""
from fractions import Fraction
from math import isqrt

SCALE = 1 << 256


def atan_inverse(n):
    # The alternating-series remainder is bounded by the first omitted term.
    s = Fraction()
    term = Fraction(1, n)
    k = 1
    while abs(term)*SCALE*256 > k:
        s += term/k
        k += 2
        term /= -n*n
    return s


pi = Fraction(round(SCALE*(16*atan_inverse(5)-4*atan_inverse(239))), SCALE)
tau = 2*pi


def hypot(*v):
    squared = sum(Fraction(c)**2 for c in v)*SCALE*SCALE
    base = isqrt(squared.numerator//squared.denominator)
    return Fraction(base + int(4*squared > (2*base+1)**2), SCALE)


def radians(degrees):
    return degrees*pi/180


def degrees(angle):
    return angle*180/pi


def sin(angle):
    x = (angle+pi)%tau-pi
    if x > pi/2:
        x = pi-x
    elif x < -pi/2:
        x = -pi-x
    term = round(x*SCALE)
    total = term
    i = 1
    while term:
        i += 2
        term = round(-term*x*x/(i*(i-1)))
        total += term
    return Fraction(total, SCALE)


def cos(angle):
    return sin(angle+pi/2)


def project_numbers(value):
    # Serialize rational dimensions at 60 decimal places. This is finer
    # than the Q127.128 step. Keep structural integer fields as integers.
    if isinstance(value, Fraction):
        return Fraction(round(value*10**60), 10**60)
    if isinstance(value, (tuple, list)):
        return [project_numbers(v) for v in value]
    if isinstance(value, dict):
        return {key: project_numbers(value[key]) for key in sorted(value)}
    return value
