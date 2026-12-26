class Stack:
    def __init__(self): self.items = []
def put(stack, item): stack.items.append(item)
def bump(xs, at): xs[at] += 1
s = Stack()
for i in range(20000): put(s, i)
c = [0] * 20000
for i in range(20000): bump(c, i)
