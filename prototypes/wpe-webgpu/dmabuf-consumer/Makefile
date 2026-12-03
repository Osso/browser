CC ?= cc
PKGS := egl glesv2 gbm libdrm
CPPFLAGS += $(shell pkg-config --cflags $(PKGS))
CFLAGS ?= -O2
CFLAGS += -std=c11 -D_GNU_SOURCE -Wall -Wextra -Werror
LDLIBS += $(shell pkg-config --libs $(PKGS))
BUILD := ../../../target/dmabuf-consumer
RENDER_NODE ?= /dev/dri/renderD128

.PHONY: all test
all: $(BUILD)/consumer $(BUILD)/fixture

$(BUILD):
	mkdir -p $@

$(BUILD)/%: %.c | $(BUILD)
	$(CC) $(CPPFLAGS) $(CFLAGS) $(LDFLAGS) $< $(LDLIBS) -o $@

test: all
	timeout --kill-after=2s 45s $(BUILD)/fixture $(BUILD)/consumer $(RENDER_NODE)
