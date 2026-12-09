s = ""
for i in range(300000):
    s += str(i % 10)
    if i % 1000 == 999:
        s += "\n"
print(len(s))
words = ""
for i in range(20000):
    words = words + f"spud{i} "
print(len(words), len(words.split()), "true" if "spud19999" in words else "false")
