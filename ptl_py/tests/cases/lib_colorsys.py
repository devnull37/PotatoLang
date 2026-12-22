import colorsys

values = [0.0, 0.2, 0.5, 0.75, 1.0]
for r in values:
    for g in values[::2]:
        for b in values[1::2]:
            hsv = colorsys.rgb_to_hsv(r, g, b)
            hls = colorsys.rgb_to_hls(r, g, b)
            yiq = colorsys.rgb_to_yiq(r, g, b)
            print(r, g, b, hsv, hls, yiq)
            print(colorsys.hsv_to_rgb(*hsv), colorsys.hls_to_rgb(*hls), colorsys.yiq_to_rgb(*yiq))
for i in range(9):
    print(colorsys.hsv_to_rgb(i / 8, 0.8, 0.9), colorsys.hls_to_rgb(i / 7, 0.3, 0.6))
print(colorsys.yiq_to_rgb(1.0, 1.0, -1.0), colorsys.rgb_to_hsv(255, 128, 0), colorsys.rgb_to_hls(10, 10, 10))
