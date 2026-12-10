"""一个只认最常用转义的终端屏幕（`toolcmp.py` 比界面用；只用标准库，pyte 不一定装着）。

认的：可见字（中文等宽字占两格，照 `unicodedata.east_asian_width`）、`\\r`、`\\n`、`\\b`、`\\t`；CSI 的光标移动（`A B C D E F G H
f d`）、清屏清行（`J K`）、插删字和行（`@ P X L M`）、滚动区（`r`）和滚动（`S T`）、颜色和别的私有开关（`m`、`?…h/l` 照收不画）；
ESC `7`/`8`（存、取光标）、`M`（反向换行）、`D`、`E`；OSC、DCS、APC 这些字串整段跳过。备用屏（`?1049h`/`l`）各留一份。
够看两个程序画出来的字是不是一样，不管颜色。
"""

import unicodedata


def width(ch):
    if ch == "\x00":
        return 0
    if unicodedata.combining(ch):
        return 0
    cat = unicodedata.category(ch)
    if cat in ("Mn", "Me", "Cf"):
        return 0
    return 2 if unicodedata.east_asian_width(ch) in ("W", "F") else 1


class Screen:
    def __init__(self, rows, cols):
        self.rows, self.cols = rows, cols
        self.main = self._blank()
        self.alt = self._blank()
        self.grid = self.main
        self.y = self.x = 0
        self.saved = (0, 0)
        self.top, self.bottom = 0, rows - 1
        self.state = "text"
        self.buf = ""
        self.pending_wrap = False
        self.dec = b""

    def _blank(self):
        return [[" "] * self.cols for _ in range(self.rows)]

    def text(self):
        out = []
        for row in self.grid:
            out.append("".join(c for c in row if c != "").rstrip())
        return "\n".join(out)

    def feed(self, data):
        if isinstance(data, bytes):
            data = self.dec + data
            # 留下半个 UTF-8 字到下一块。
            cut = len(data)
            for back in range(1, 4):
                if len(data) >= back and (data[-back] & 0xC0) == 0xC0:
                    need = 2 if data[-back] >= 0xC0 else 1
                    need = 3 if data[-back] >= 0xE0 else need
                    need = 4 if data[-back] >= 0xF0 else need
                    if need > back:
                        cut = len(data) - back
                    break
            self.dec = data[cut:]
            data = data[:cut].decode("utf-8", "replace")
        for ch in data:
            self._ch(ch)

    def _scroll_up(self, n=1):
        for _ in range(n):
            del self.grid[self.top]
            self.grid.insert(self.bottom, [" "] * self.cols)

    def _scroll_down(self, n=1):
        for _ in range(n):
            del self.grid[self.bottom]
            self.grid.insert(self.top, [" "] * self.cols)

    def _lf(self):
        if self.y == self.bottom:
            self._scroll_up()
        elif self.y < self.rows - 1:
            self.y += 1

    def _put(self, ch):
        w = width(ch)
        if w == 0:
            return
        if self.pending_wrap or self.x + w > self.cols:
            self.pending_wrap = False
            self.x = 0
            self._lf()
        row = self.grid[self.y]
        row[self.x] = ch
        if w == 2 and self.x + 1 < self.cols:
            row[self.x + 1] = ""
        self.x += w
        if self.x >= self.cols:
            self.x = self.cols - 1
            self.pending_wrap = True

    def _ch(self, ch):
        st = self.state
        if st == "text":
            if ch == "\x1b":
                self.state, self.buf = "esc", ""
            elif ch == "\r":
                self.x, self.pending_wrap = 0, False
            elif ch == "\n":
                self.pending_wrap = False
                self._lf()
            elif ch == "\b":
                self.x, self.pending_wrap = max(0, self.x - 1), False
            elif ch == "\t":
                self.x = min(self.cols - 1, (self.x // 8 + 1) * 8)
            elif ch < " " or ch == "\x7f":
                pass
            else:
                self._put(ch)
        elif st == "esc":
            if ch == "[":
                self.state, self.buf = "csi", ""
            elif ch in "]PX^_":
                self.state = "str"
            elif ch in "()*+":
                self.state = "charset"
            elif ch == "7":
                self.saved, self.state = (self.y, self.x), "text"
            elif ch == "8":
                (self.y, self.x), self.state = self.saved, "text"
            elif ch == "M":
                if self.y == self.top:
                    self._scroll_down()
                else:
                    self.y = max(0, self.y - 1)
                self.state = "text"
            elif ch == "D":
                self._lf()
                self.state = "text"
            elif ch == "E":
                self.x = 0
                self._lf()
                self.state = "text"
            else:
                self.state = "text"
        elif st == "charset":
            self.state = "text"
        elif st == "str":
            if ch == "\x07":
                self.state = "text"
            elif ch == "\x1b":
                self.state = "str_esc"
        elif st == "str_esc":
            self.state = "text" if ch == "\\" else "str"
        elif st == "csi":
            if "\x40" <= ch <= "\x7e":
                self._csi(self.buf, ch)
                self.state = "text"
            else:
                self.buf += ch

    def _csi(self, params, final):
        private = params[:1] if params[:1] in "?<=>" else ""
        body = params[len(private):]
        if any(c in body for c in "$ \"'"):
            return
        nums = []
        for p in body.split(";"):
            p = p.split(":")[0]
            nums.append(int(p) if p.isdigit() else None)

        def n(i=0, d=1):
            v = nums[i] if i < len(nums) else None
            return d if v is None or v == 0 else v

        def raw(i=0):
            v = nums[i] if i < len(nums) else None
            return v or 0

        if private == "?" and final in "hl":
            if 1049 in nums or 47 in nums or 1047 in nums:
                if final == "h":
                    self.alt = self._blank()
                    self.grid = self.alt
                else:
                    self.grid = self.main
            return
        if private:
            return
        self.pending_wrap = False if final not in "m" else self.pending_wrap
        if final == "m":
            return
        if final in "Hf":
            self.y = min(self.rows - 1, n(0) - 1)
            self.x = min(self.cols - 1, n(1) - 1)
        elif final == "A":
            self.y = max(0, self.y - n())
        elif final == "B":
            self.y = min(self.rows - 1, self.y + n())
        elif final == "C":
            self.x = min(self.cols - 1, self.x + n())
        elif final == "D":
            self.x = max(0, self.x - n())
        elif final == "E":
            self.y, self.x = min(self.rows - 1, self.y + n()), 0
        elif final == "F":
            self.y, self.x = max(0, self.y - n()), 0
        elif final == "G":
            self.x = min(self.cols - 1, n() - 1)
        elif final == "d":
            self.y = min(self.rows - 1, n() - 1)
        elif final == "J":
            mode = raw()
            if mode == 0:
                self.grid[self.y][self.x:] = [" "] * (self.cols - self.x)
                for r in range(self.y + 1, self.rows):
                    self.grid[r] = [" "] * self.cols
            elif mode == 1:
                for r in range(0, self.y):
                    self.grid[r] = [" "] * self.cols
                self.grid[self.y][: self.x + 1] = [" "] * (self.x + 1)
            else:
                for r in range(self.rows):
                    self.grid[r] = [" "] * self.cols
        elif final == "K":
            mode = raw()
            row = self.grid[self.y]
            if mode == 0:
                row[self.x:] = [" "] * (self.cols - self.x)
            elif mode == 1:
                row[: self.x + 1] = [" "] * (self.x + 1)
            else:
                self.grid[self.y] = [" "] * self.cols
        elif final == "X":
            row = self.grid[self.y]
            for i in range(self.x, min(self.cols, self.x + n())):
                row[i] = " "
        elif final == "@":
            row = self.grid[self.y]
            for _ in range(n()):
                row.insert(self.x, " ")
                row.pop()
        elif final == "P":
            row = self.grid[self.y]
            for _ in range(n()):
                del row[self.x]
                row.append(" ")
        elif final == "L":
            if self.top <= self.y <= self.bottom:
                for _ in range(n()):
                    del self.grid[self.bottom]
                    self.grid.insert(self.y, [" "] * self.cols)
        elif final == "M":
            if self.top <= self.y <= self.bottom:
                for _ in range(n()):
                    del self.grid[self.y]
                    self.grid.insert(self.bottom, [" "] * self.cols)
        elif final == "r":
            self.top = n(0) - 1
            self.bottom = (nums[1] if len(nums) > 1 and nums[1] else self.rows) - 1
            self.top = max(0, min(self.top, self.rows - 1))
            self.bottom = max(self.top, min(self.bottom, self.rows - 1))
            self.y = self.x = 0
        elif final == "S":
            self._scroll_up(n())
        elif final == "T":
            self._scroll_down(n())
