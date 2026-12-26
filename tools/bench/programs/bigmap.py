seen = {}
for i in range(20000):
    key = i * 7919 % 10007
    seen[key] = seen.get(key, 0) + 1
