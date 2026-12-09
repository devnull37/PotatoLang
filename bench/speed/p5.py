#!/usr/bin/env python3
"""Measure P5 on the bench/speed Python references using canonical Yukon twins."""
import importlib.util
from pathlib import Path
spec=importlib.util.spec_from_file_location('p5',Path(__file__).resolve().parents[1]/'perf/p5.py')
p5=importlib.util.module_from_spec(spec)
spec.loader.exec_module(p5)
if __name__=='__main__':raise SystemExit(p5.main('speed'))
