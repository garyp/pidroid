## Example: a curve that follows sliders

The sliders write /a and /b in the data model; sample() and evaluate() read them, so the chart and the readout change as the user drags, with no turn for you. Initial values go in the data model.

<a2ui>
surface("wave")
$/a = 2
$/b = 1
ampSlider = Slider(label="Amplitude", min=0, max=5, value=$/a)
freqSlider = Slider(label="Frequency", min=0.5, max=4, value=$/b)
peakLabel = Text("Peak height:")
peakValue = Text(evaluate("a", {a: $/a}))
readout = Row([peakLabel, peakValue])
chart = Chart("line", [{label: "y = a sin(bx)", points: sample("a*sin(b*x)", {a: $/a, b: $/b}, 0, 6.28, 200)}], "Sine wave: height follows the amplitude slider, number of waves follows the frequency slider", xLabel="x", yLabel="y", yMin=-5, yMax=5)
root = Column([ampSlider, freqSlider, readout, chart])
</a2ui>

Data you already have needs no formula: Chart("bar", [{label: "Sales", points: [["Mon", 4], ["Tue", 7]]}], "Sales by day"). To compare several things, give each its own series. A log axis: yScale="log".
