i = acc = 0
while i < 3_000_000:
    acc = (acc + i * 7) % 1_000_003
    i += 1
print(acc)
