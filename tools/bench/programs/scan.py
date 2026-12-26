def is_vowel(text, at):
    ch = text[at:at + 1]
    return ch == "a" or ch == "e"
text = "the quick brown fox jumps over the lazy dog " * 500
found = 0
for i in range(len(text)):
    if is_vowel(text, i):
        found += 1
