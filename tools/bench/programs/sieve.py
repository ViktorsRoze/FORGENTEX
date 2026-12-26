def sieve(limit):
    marks = [True] * (limit + 1)
    count = 0
    for n in range(2, limit + 1):
        if marks[n]:
            count += 1
            k = n * n
            while k <= limit:
                marks[k] = False
                k += n
    return count
sieve(100000)
