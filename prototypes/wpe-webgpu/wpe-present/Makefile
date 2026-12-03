CC ?= cc
PKGS := wpe-platform-wayland-2.0 libdrm
CPPFLAGS += $(shell pkg-config --cflags $(PKGS))
CFLAGS ?= -O2
CFLAGS += -std=c11 -D_GNU_SOURCE -Wall -Wextra -Werror
LDLIBS += $(shell pkg-config --libs $(PKGS))
BUILD := ../../../target/wpe-present

.PHONY: all
all: $(BUILD)/present

$(BUILD):
	mkdir -p $@

$(BUILD)/present: present.c | $(BUILD)
	$(CC) $(CPPFLAGS) $(CFLAGS) $(LDFLAGS) $< $(LDLIBS) -o $@
