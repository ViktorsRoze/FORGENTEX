counts = {}
text = "the quick brown fox jumps over the lazy dog and the cat"
for r in range(2000):
    for word in text.split(" "):
        counts[word] = counts.get(word, 0) + 1
