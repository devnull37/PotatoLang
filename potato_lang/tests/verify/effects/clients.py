import ftplib
import smtplib


def send(host, msg):
    with smtplib.SMTP(host) as server:
        server.send_message(msg)


def upload(host, name, data):
    ftp = ftplib.FTP(host)
    ftp.storbinary('STOR ' + name, data)


def native():
    import ctypes
    return ctypes.CDLL('libc.so.6').getpid()
