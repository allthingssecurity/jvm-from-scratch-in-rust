# Chapter 21: What it cost and what it is good for

The book's last chapter adds cortado up: lines of Rust, `unsafe` blocks and their `SAFETY` comments, unit tests,
Java programs and war stories at every snapshot tag, then one table of the earlier chapters' measurements against
HotSpot, then the size of what cortado leaves out, counted in HotSpot's own source. Nothing here builds or runs
a JVM: the scripts read git objects and results files.

**VM:** none for `run.sh`, `count.py` and `summary.py` (any machine with git and Python 3). `hotspot-sizes.sh`
ran on jvm2, an e2-standard-2, in a sparse checkout of the JDK's source at tag jdk-21+35.

## Run it

From `code/ch21-design/` of tag `ch21`, on your own machine (the repository needs the tags `ch02` to `ch20`):

```
$ ./run.sh
$ python3 count.py ch20
$ python3 summary.py
```

`count.py` with no argument counts the working tree, with a tag, a branch or a commit counts that. For the HotSpot
sizes, make the checkout its header shows (about 25 MB), then:

```
$ ./hotspot-sizes.sh ~/jdk21
```

## What you should see

`run.sh`: the growth table, ending
`ch20    49,568    41,353     3,420       190       186         0       146       260       230        19`, with 0 in the
column `no-SAFETY` on every row. `summary.py`: the table of section 21.3, ratios included. `hotspot-sizes.sh`:
`903440 lines  2773 files  all of share` and `158968 lines   140 files  opto (C2)`.

## Results to compare with, and time

`results/raw/ch21-growth.txt`, `ch21-count-ch18.txt`, `ch21-count-ch19.txt`, `ch21-count-ch20.txt`,
`ch21-summary.txt`, `ch21-hotspot-sizes-std2.txt`. `run.sh` takes under two seconds, `summary.py` less;
`summary.py` reads the results files of chapters 10, 12, 18 and 20, which must be in `results/raw/`.
