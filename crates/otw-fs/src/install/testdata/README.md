# Test data of the install

`sgdisk-64mib.bin`: the partition table GPT fdisk (sgdisk) 1.0.10 writes
to an empty 64 MiB file: its first 34 sectors (protective MBR, primary
header, entries) followed by its last 33 (backup entries, backup
header), 512 bytes each. `gpt_tests.rs` expects OTW to write the same
bytes. Made with:

    truncate -s 64M t.img
    sgdisk -a 2048 -U 11111111-2222-3333-4444-555555555555 \
      -n 1:2048:34815 -t 1:ef00 -u 1:AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE -c 1:OTW \
      -n 2:34816:129023 -t 2:0700 -u 2:01234567-89AB-CDEF-0123-456789ABCDEF -c 2:OTW-C t.img
    (head -c $((34*512)) t.img; tail -c $((33*512)) t.img) > sgdisk-64mib.bin

The tests need no sgdisk: the bytes are kept here.
