import os

LOCK_EX = 2
LOCK_NB = 4
LOCK_UN = 8

if os.name == "nt":
    import msvcrt

    def flock(file_obj, operation):
        fd = file_obj.fileno() if hasattr(file_obj, "fileno") else int(file_obj)
        pos = os.lseek(fd, 0, os.SEEK_CUR)
        os.lseek(fd, 0, os.SEEK_SET)
        try:
            if operation & LOCK_UN:
                msvcrt.locking(fd, msvcrt.LK_UNLCK, 1)
            elif operation & LOCK_NB:
                try:
                    msvcrt.locking(fd, msvcrt.LK_NBLCK, 1)
                except OSError as err:
                    raise BlockingIOError(str(err)) from err
            else:
                msvcrt.locking(fd, msvcrt.LK_LOCK, 1)
        finally:
            os.lseek(fd, pos, os.SEEK_SET)
else:
    import fcntl as _fcntl

    LOCK_EX = _fcntl.LOCK_EX
    LOCK_NB = _fcntl.LOCK_NB
    LOCK_UN = _fcntl.LOCK_UN

    def flock(file_obj, operation):
        _fcntl.flock(file_obj, operation)
