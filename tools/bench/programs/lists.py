class Point:
    __slots__ = ("x", "y")
    def __init__(self, x, y):
        self.x = x; self.y = y
def weight(points, at):
    return points[at].x * 2 + points[at].y
points = []
for i in range(2000):
    points.append(Point(i, i + 1))
total = 0
for r in range(5):
    for i in range(len(points)):
        total += weight(points, i)
